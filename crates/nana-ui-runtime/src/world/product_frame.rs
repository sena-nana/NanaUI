//! One product frame driven by hand, for tests that count a frame's work.
//!
//! This crate's tests reach it through [`super::reflow_oracle`]. Crates whose
//! components hold the same gates (the virtual lists of `nana-ui-widgets`)
//! reach it as `__framework` items behind the `test-support` feature, which
//! only a dev-dependency turns on.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use nana_text::NativeTextEngine;
use nana_text::font::{FaceDescriptor, FallbackPolicy, FontSystem, GenericFamily};

use super::{DocumentId, StableNodeId};
use crate::{AppContext, LayoutViewport, NanaTextEngineShaper};

/// What the layout passes of one frame did, summed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStats {
    pub execution: crate::layout_engine::LayoutExecutionStats,
    pub frontier: crate::LayoutFrontierStats,
    pub text: nana_text::TextWorkCounters,
    pub layout_passes: usize,
    pub entities_spawned: usize,
    pub entities_despawned: usize,
}

impl FrameStats {
    fn record_layout_pass(
        &mut self,
        execution: crate::layout_engine::LayoutExecutionStats,
        frontier: crate::LayoutFrontierStats,
    ) {
        self.layout_passes = self.layout_passes.saturating_add(1);
        self.execution.measure_nodes = self
            .execution
            .measure_nodes
            .saturating_add(execution.measure_nodes);
        self.execution.measure_cache_hits = self
            .execution
            .measure_cache_hits
            .saturating_add(execution.measure_cache_hits);
        self.execution.measure_cache_misses = self
            .execution
            .measure_cache_misses
            .saturating_add(execution.measure_cache_misses);
        self.execution.placement_nodes = self
            .execution
            .placement_nodes
            .saturating_add(execution.placement_nodes);
        self.execution.origin_only_updates = self
            .execution
            .origin_only_updates
            .saturating_add(execution.origin_only_updates);
        self.execution.moved_subtrees_kept = self
            .execution
            .moved_subtrees_kept
            .saturating_add(execution.moved_subtrees_kept);
        self.execution.placement_plans_reused = self
            .execution
            .placement_plans_reused
            .saturating_add(execution.placement_plans_reused);
        self.execution.measure_plans_reused = self
            .execution
            .measure_plans_reused
            .saturating_add(execution.measure_plans_reused);
        self.execution.suffixes_replayed = self
            .execution
            .suffixes_replayed
            .saturating_add(execution.suffixes_replayed);
        self.execution.children_measured = self
            .execution
            .children_measured
            .saturating_add(execution.children_measured);
        self.execution.inline_reflows = self
            .execution
            .inline_reflows
            .saturating_add(execution.inline_reflows);
        self.execution.inline_atomic_measure_requests = self
            .execution
            .inline_atomic_measure_requests
            .saturating_add(execution.inline_atomic_measure_requests);
        self.execution.containers_uncacheable = self
            .execution
            .containers_uncacheable
            .saturating_add(execution.containers_uncacheable);
        self.execution.plan_misses = self
            .execution
            .plan_misses
            .saturating_add(execution.plan_misses);
        self.execution.plan_rebuilds = self
            .execution
            .plan_rebuilds
            .saturating_add(execution.plan_rebuilds);
        self.execution.local_context_fallbacks = self
            .execution
            .local_context_fallbacks
            .saturating_add(execution.local_context_fallbacks);
        self.execution.retain_sweeps = self
            .execution
            .retain_sweeps
            .saturating_add(execution.retain_sweeps);
        self.execution.measure_stack_per_level = self
            .execution
            .measure_stack_per_level
            .max(execution.measure_stack_per_level);
        self.execution.placement_stack_per_level = self
            .execution
            .placement_stack_per_level
            .max(execution.placement_stack_per_level);
        self.execution.placement_boundaries = self
            .execution
            .placement_boundaries
            .saturating_add(execution.placement_boundaries);
        self.execution.line_boxes_settled = self
            .execution
            .line_boxes_settled
            .saturating_add(execution.line_boxes_settled);

        self.frontier.seeds = self.frontier.seeds.saturating_add(frontier.seeds);
        self.frontier.seed_merges = self
            .frontier
            .seed_merges
            .saturating_add(frontier.seed_merges);
        self.frontier.nodes_measure = self
            .frontier
            .nodes_measure
            .saturating_add(frontier.nodes_measure);
        self.frontier.nodes_placement = self
            .frontier
            .nodes_placement
            .saturating_add(frontier.nodes_placement);
        self.frontier.contexts = self.frontier.contexts.saturating_add(frontier.contexts);
        self.frontier.nodes_writing = self
            .frontier
            .nodes_writing
            .saturating_add(frontier.nodes_writing);
        self.frontier.dependency_edges_visited = self
            .frontier
            .dependency_edges_visited
            .saturating_add(frontier.dependency_edges_visited);
        self.frontier.propagations_stopped = self
            .frontier
            .propagations_stopped
            .saturating_add(frontier.propagations_stopped);
        self.frontier.local_subtree_fallbacks = self
            .frontier
            .local_subtree_fallbacks
            .saturating_add(frontier.local_subtree_fallbacks);
        self.frontier.full_document_fallbacks = self
            .frontier
            .full_document_fallbacks
            .saturating_add(frontier.full_document_fallbacks);
        self.frontier.graph_edges = self
            .frontier
            .graph_edges
            .saturating_add(frontier.graph_edges);
        self.frontier.scratch_entries = self
            .frontier
            .scratch_entries
            .saturating_add(frontier.scratch_entries);
        self.frontier.constraint.seeds = self
            .frontier
            .constraint
            .seeds
            .saturating_add(frontier.constraint.seeds);
        self.frontier.constraint.considered = self
            .frontier
            .constraint
            .considered
            .saturating_add(frontier.constraint.considered);
        self.frontier.constraint.remeasured = self
            .frontier
            .constraint
            .remeasured
            .saturating_add(frontier.constraint.remeasured);
    }
}

/// The product text engine over the bundled UI face alone, so a label
/// measures the same on every machine.
pub fn bundled_face_shaper() -> NanaTextEngineShaper {
    let mut policy = FallbackPolicy::empty();
    policy.set_generic(GenericFamily::SansSerif, ["Noto Sans SC"]);
    let mut fonts = FontSystem::with_policy(policy);
    fonts
        .register_file(
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../nana-ui-core/assets/fonts/NotoSansSC-Variable.ttf"
            ),
            &FaceDescriptor::default(),
        )
        .expect("the bundled UI face registers");
    NanaTextEngineShaper::new(Arc::new(Mutex::new(NativeTextEngine::new(fonts))))
}

/// One product frame, in the order `RuntimeDocument::flush` runs it: shape
/// scheduled text, merge what shaping queued, lay out, re-shape the laid-out
/// scope. Returns the frame's layout and text stats; an idle frame returns zero.
pub fn product_frame(
    context: &mut AppContext,
    document: DocumentId,
    viewport: LayoutViewport,
    shaper: &mut NanaTextEngineShaper,
) -> FrameStats {
    frame(context, document, viewport, shaper, false, None, None)
}

pub(super) fn frame(
    context: &mut AppContext,
    document: DocumentId,
    viewport: LayoutViewport,
    shaper: &mut NanaTextEngineShaper,
    mut resized: bool,
    mut seeded: Option<&mut HashSet<StableNodeId>>,
    mut accessible: Option<&mut crate::SystemWork>,
) -> FrameStats {
    context.observe_text_shaper(shaper);
    context.begin_frame_profile();
    let mut drained_any = false;
    let mut stats = FrameStats::default();
    // Nodes some pass marked INPUT for more than a layout move, as
    // `RuntimeDocument::flush` keeps them apart.
    let mut seeded_input = HashSet::new();
    for _ in 0..8 {
        let work = context.take_system_work_for(document);
        stats.entities_spawned = stats.entities_spawned.saturating_add(work.entities_spawned);
        stats.entities_despawned = stats
            .entities_despawned
            .saturating_add(work.entities_despawned);
        drained_any |= !work.is_empty() || resized;
        if let Some(drained) = accessible.as_deref_mut() {
            drained.generation = work.generation;
            drained.accessibility.extend(&work.accessibility);
            drained
                .accessibility_removals
                .extend(&work.accessibility_removals);
            drained.input_hit_test.extend(&work.input_hit_test);
            drained.transform.extend(&work.transform);
            drained.transform_kept.extend(&work.transform_kept);
            drained.layout_moved.extend(&work.layout_moved);
            drained.layout_reshaped.extend(&work.layout_reshaped);
            for id in &work.input_hit_test {
                if work.accessibility_moved.binary_search(id).is_ok() {
                    drained.accessibility_moved.push(*id);
                } else if work.accessibility_scrolled.binary_search(id).is_ok() {
                    drained.accessibility_scrolled.push(*id);
                } else {
                    seeded_input.insert(*id);
                }
            }
        }
        if work.is_empty() && !resized {
            break;
        }
        context.resolve_styles(&work.style).unwrap();
        context.shape_text(&work.text, shaper).unwrap();
        let mut seeds = work.layout_frontier_seeds.clone();
        seeds.extend(context.take_layout_frontier_seeds(document));
        if let Some(seeded) = seeded.as_deref_mut() {
            seeded.extend(seeds.iter().map(|seed| seed.node));
        }
        if resized {
            context
                .layout_document_for_viewport(document, viewport, &seeds)
                .unwrap();
            resized = false;
            stats.record_layout_pass(
                context.layout_execution_stats(document),
                context.layout_frontier_stats(document),
            );
        } else if seeds.is_empty() {
            continue;
        } else {
            context
                .layout_document_with_frontier(document, viewport, &seeds)
                .unwrap();
            stats.record_layout_pass(
                context.layout_execution_stats(document),
                context.layout_frontier_stats(document),
            );
        }
        let mut scope = context.take_last_layout_scope();
        for _ in 0..4 {
            if !context
                .shape_text_for_layout_scoped(&scope, shaper)
                .unwrap()
            {
                break;
            }
            let seeds = context.take_layout_frontier_seeds(document);
            if seeds.is_empty() {
                break;
            }
            if let Some(seeded) = seeded.as_deref_mut() {
                seeded.extend(seeds.iter().map(|seed| seed.node));
            }
            context
                .layout_document_with_frontier(document, viewport, &seeds)
                .unwrap();
            stats.record_layout_pass(
                context.layout_execution_stats(document),
                context.layout_frontier_stats(document),
            );
            scope = context.take_last_layout_scope();
        }
    }
    context.finish_frame_profile();
    if let Some(drained) = accessible {
        drained
            .accessibility_moved
            .retain(|id| !seeded_input.contains(id));
        drained.accessibility_moved.sort_unstable();
        drained.accessibility_moved.dedup();
        drained.accessibility_scrolled.sort_unstable();
        drained.accessibility_scrolled.dedup();
        // A box one pass moved and another scrolled is neither alone: its
        // subtree projects again.
        let moved = std::mem::take(&mut drained.accessibility_moved);
        let scrolled = std::mem::take(&mut drained.accessibility_scrolled);
        drained.accessibility_scrolled = scrolled
            .iter()
            .copied()
            .filter(|id| !seeded_input.contains(id) && moved.binary_search(id).is_err())
            .collect();
        drained.accessibility_moved = moved
            .into_iter()
            .filter(|id| scrolled.binary_search(id).is_err())
            .collect();
        drained.layout_moved.sort_unstable();
        drained.layout_moved.dedup();
        drained.layout_reshaped.sort_unstable();
        drained.layout_reshaped.dedup();
        drained.transform.sort_unstable();
        drained.transform.dedup();
        drained.transform_kept.sort_unstable();
        drained.transform_kept.dedup();
    }
    if drained_any {
        stats.text = context.world().last_text_work_counters();
    }
    stats
}
