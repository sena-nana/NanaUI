//! What a virtual list costs does not follow its collection: a row growing,
//! a jump far past the window and a locale switch cost the window the list
//! mounts, at 10k rows as at a million.

use std::sync::Arc;

use nana_ui_runtime::__framework::{FrameStats, bundled_face_shaper, product_frame};
use nana_ui_runtime::{
    AppContext, Locale, LocalizedText, MessageTable, NanaTextEngineShaper, ScrollOffset, Text,
};

use super::virtual_scroll::{Feed, Pass, ROW, document, grow, port, viewport};
use crate::virtual_list::VirtualListLayout;
use crate::virtualize_retained::{VirtualList, VirtualListItems};

const MESSAGES: u64 = 50;

/// What one frame cost, in the units the gates name.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Cost {
    seeds: usize,
    frontier_measure: usize,
    frontier_placement: usize,
    contexts: usize,
    edges: usize,
    /// Nodes that computed a used size: subtree walks, and fixed-size boxes
    /// resolving their own style.
    measured: usize,
    placed: usize,
    origin_only: usize,
    children_walked: usize,
    plan_misses: usize,
    /// Plans recorded again over an old one for the same container and
    /// constraint.
    plan_rebuilds: usize,
    /// Sequential containers that replayed only the part after a change.
    suffixes_replayed: usize,
    local_fallbacks: usize,
    full_fallbacks: usize,
}

impl From<FrameStats> for Cost {
    fn from(stats: FrameStats) -> Self {
        Self {
            seeds: stats.frontier.seeds,
            frontier_measure: stats.frontier.nodes_measure,
            frontier_placement: stats.frontier.nodes_placement,
            contexts: stats.frontier.contexts,
            edges: stats.frontier.dependency_edges_visited,
            measured: stats.execution.measure_nodes,
            placed: stats.execution.placement_nodes,
            origin_only: stats.execution.origin_only_updates,
            children_walked: stats.execution.children_measured,
            plan_misses: stats.execution.plan_misses,
            plan_rebuilds: stats.execution.plan_rebuilds,
            suffixes_replayed: stats.execution.suffixes_replayed,
            local_fallbacks: stats.frontier.local_subtree_fallbacks,
            full_fallbacks: stats.frontier.full_document_fallbacks,
        }
    }
}

/// English and Chinese for every message.
fn catalog() -> Arc<MessageTable> {
    let mut table = MessageTable::new();
    for message in 0..MESSAGES {
        let key = format!("item.{message}");
        table = table
            .with("en-us", &key, &format!("Item {message} of {{count}}"))
            .with("zh-cn", &key, &format!("第 {message} 项，共 {{count}} 项"));
    }
    Arc::new(table)
}

/// A virtual list of `rows` localized rows in a ScrollView 40 rows tall, in
/// en-US, with its window mounted and laid out.
struct LocalizedFeed {
    context: AppContext,
    shaper: NanaTextEngineShaper,
    items: VirtualListItems<u64, Text>,
}

impl LocalizedFeed {
    fn new(rows: usize) -> Self {
        let mut context = AppContext::new();
        context.set_message_catalog(Some(catalog()));
        context.set_default_locale(Locale::parse("en-us"));
        let (scroll, list) = port(&mut context);
        let mut shaper = bundled_face_shaper();
        product_frame(&mut context, document(), viewport(), &mut shaper);
        let layout = VirtualListLayout::uniform(rows, 24.0);
        let mut items = VirtualListItems::<u64, Text>::default();
        VirtualList::sync_retained_in(
            &mut context,
            scroll,
            list,
            &mut items,
            &layout,
            8.0 * 24.0,
            0,
            &[],
            |index| index as u64,
            |key| usize::try_from(*key).ok(),
            |index, _| {
                Text::localized(
                    LocalizedText::new(&format!("item.{}", index as u64 % MESSAGES))
                        .arg("count", index),
                )
            },
        )
        .unwrap();
        product_frame(&mut context, document(), viewport(), &mut shaper);
        Self {
            context,
            shaper,
            items,
        }
    }

    /// Switch the application to `locale` and run the frame that followed.
    fn switch(&mut self, locale: Option<Locale>) -> FrameStats {
        self.context.set_default_locale(locale);
        product_frame(&mut self.context, document(), viewport(), &mut self.shaper)
    }
}

fn lays_nothing_out(work: &FrameStats) -> bool {
    (
        work.execution.measure_nodes,
        work.execution.placement_nodes,
        work.text.text_nodes_shaped,
    ) == (0, 0, 0)
}

fn far_scroll(rows: usize) -> (FrameStats, Pass, FrameStats, usize) {
    let mut feed = Feed::new(rows);
    feed.cx.rebuild_hit_test(document());
    // Far past the window: none of its rows stays mounted.
    feed.cx
        .scroll_to(
            feed.scroll,
            ScrollOffset {
                x: 0.0,
                y: 1_000.0 * ROW,
            },
        )
        .unwrap();
    let scrolled = feed.frame();
    for (scroller, delta) in feed.cx.take_scroll_hit_updates() {
        feed.cx.update_hit_test_scroll(document(), scroller, delta);
    }
    let pass = feed.sync();
    let placed = feed.frame();
    (scrolled, pass, placed, feed.mounted().len())
}

/// Issue #262's feed of 100k and of 1M rows: a visible row growing by 8 px
/// costs the same at both sizes -- the list's window, never its rows. Only
/// the row index's depth, O(log C) entries over C chunks, follows the
/// collection.
#[test]
fn issue259_a_virtual_row_growing_costs_the_same_at_100k_and_1m() {
    let mut costs = Vec::new();
    for rows in [100_000, 1_000_000] {
        let mut feed = Feed::new(rows);
        feed.scroll_to_row(rows / 2);
        let growth = grow(&mut feed, 10);
        costs.push((
            growth.pass,
            growth.lookups,
            Cost::from(growth.laid),
            Cost::from(growth.placed),
        ));
    }
    assert_eq!(costs[0], costs[1]);
}

/// A virtual list scroll: the scroll-only frame lays nothing out; the list's
/// sync materializes the new window and the frame lays it out at the same
/// cost regardless of total collection size.
#[test]
fn issue381_a_virtual_list_scroll_counts_the_window_it_mounts() {
    let (scrolled, pass, placed, mounted) = far_scroll(10_000);
    assert!(lays_nothing_out(&scrolled), "{scrolled:?}");
    // Materialized rows are the new window's.
    assert_eq!(pass.materialized, mounted, "{pass:?}");
    assert_eq!(placed.frontier.full_document_fallbacks, 0, "{placed:?}");
    let (_, _, larger, larger_mounted) = far_scroll(1_000_000);
    assert_eq!(larger_mounted, mounted);
    assert_eq!(
        (
            larger.execution.measure_nodes,
            larger.execution.placement_nodes
        ),
        (
            placed.execution.measure_nodes,
            placed.execution.placement_nodes
        )
    );
}

/// Issue #269: a virtual list of localized rows switches locale at the same
/// cost at 100k and at 1M rows: its mounted rows resolve, no logical row is
/// looked up.
#[test]
fn issue259_a_localized_virtual_list_switches_at_the_same_cost_at_any_size() {
    let mut costs = Vec::new();
    for rows in [100_000, 1_000_000] {
        let mut feed = LocalizedFeed::new(rows);
        let mounted = feed.items.mounted_keys().len();
        assert!(mounted > 0);
        let frame = feed.switch(Locale::parse("zh-cn"));
        assert_eq!(frame.frontier.full_document_fallbacks, 0);
        costs.push((frame.text.text_nodes_shaped, Cost::from(frame)));
    }
    assert_eq!(costs[0], costs[1]);
}

#[test]
fn issue269_gate_e_a_million_virtual_rows_resolve_what_is_mounted() {
    let mut feed = LocalizedFeed::new(1_000_000);
    let mounted = feed.items.mounted_keys().len();
    assert!(mounted > 0 && mounted <= 64, "{mounted} rows");
    let frame = feed.switch(Locale::parse("zh-cn"));
    assert_eq!(frame.frontier.full_document_fallbacks, 0);
    let key = feed.items.mounted_keys()[3];
    let row = feed.items.entity(&key).unwrap().stable_id();
    assert!(
        feed.context.world().text(row).unwrap().starts_with('第'),
        "a mounted row shows the new locale"
    );
}
