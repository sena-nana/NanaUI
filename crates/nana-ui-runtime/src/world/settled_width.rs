//! The width a node is arranged by, whether or not a scrollbar shows.
//!
//! A scroll area that clears a lane for its bar
//! ([`crate::ScrollView::clear_scrollbar_lane`]) is narrower inside while
//! its content overflows. What arranges itself by its laid out width and is
//! taller one way than the other would then swing for ever: too tall, so
//! the bar shows; narrower, so it takes the shorter arrangement; which
//! fits, so the bar goes and it is wide again. Everything of that kind reads
//! its width here: the width it has beside the bar, also while there is
//! none.

use crate::{NodeMap, StableNodeId};

use super::UiWorld;

#[derive(Default)]
pub(super) struct ScrollbarLanes {
    /// Per scroll area that clears a lane, what the bar would take of its
    /// content's width and has not: zero while it is cleared.
    open: NodeMap<f32>,
    /// Per node arranged by its width, the widths it last had without and
    /// with the bar. A node only part as wide as the scroll area gives up
    /// part of the lane, which only laying it out tells.
    seen: NodeMap<Seen>,
}

#[derive(Clone, Copy)]
struct Seen {
    /// How wide the scroll areas were: another width is another answer.
    areas: f32,
    open: f32,
    cleared: Option<f32>,
}

/// The scroll areas above a node that clear a lane.
#[derive(Default)]
struct LanesAbove {
    areas: f32,
    /// What bars which do not show would take of the width.
    open: f32,
}

impl UiWorld {
    /// The lanes the pass which was just run left open, before its boxes are
    /// written.
    pub(crate) fn set_open_scrollbar_lanes(
        &mut self,
        lanes: impl IntoIterator<Item = (StableNodeId, f32)>,
    ) {
        self.scroll.lanes.open.extend(lanes);
    }

    pub(super) fn forget_scrollbar_lanes(&mut self, id: StableNodeId) {
        self.scroll.lanes.open.remove(&id);
        self.scroll.lanes.seen.remove(&id);
    }

    fn scrollbar_lanes_above(&self, id: StableNodeId) -> LanesAbove {
        let lanes = &self.scroll.lanes.open;
        let mut found = LanesAbove::default();
        if lanes.is_empty() {
            return found;
        }
        let mut above = self.parent_id(id);
        while let Some(node) = above {
            if let Some(lane) = lanes.get(&node)
                && self.vertical_scrollbar_reserve(node, self.resolved_layout_of(node)) > 0.0
            {
                found.open += lane;
                found.areas += self.nodes.local_layout(node).width;
            }
            above = self.parent_id(node);
        }
        found
    }

    /// The border-box width `id` is arranged by: as it was laid out, or as
    /// it would be beside the scrollbars that do not show.
    pub(crate) fn settled_width(&self, id: StableNodeId) -> Option<f32> {
        let width = self.component_layout_box(id)?.width;
        let lanes = self.scrollbar_lanes_above(id);
        if lanes.open <= 0.0 {
            return Some(width);
        }
        let seen = self.scroll.lanes.seen.get(&id);
        let beside = seen
            .filter(|seen| seen.open == width && seen.areas == lanes.areas)
            .and_then(|seen| seen.cleared);
        Some(beside.unwrap_or_else(|| (width - lanes.open).max(0.0)))
    }

    /// [`Self::settled_width`] after a pass that laid `id` out, which also
    /// says what a bar takes of this node's own width.
    pub(crate) fn settle_width(&mut self, id: StableNodeId) -> Option<f32> {
        let width = self.component_layout_box(id)?.width;
        let LanesAbove { areas, open } = self.scrollbar_lanes_above(id);
        let seen = &mut self.scroll.lanes.seen;
        if areas <= 0.0 {
            seen.remove(&id);
        } else if open <= 0.0 {
            if let Some(seen) = seen.get_mut(&id).filter(|seen| seen.areas == areas) {
                seen.cleared = Some(width);
            }
        } else if seen
            .get(&id)
            .is_none_or(|seen| seen.open != width || seen.areas != areas)
        {
            let cleared = None;
            seen.insert(
                id,
                Seen {
                    areas,
                    open: width,
                    cleared,
                },
            );
        }
        self.settled_width(id)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use nana_ui_core::LengthSpec::{Fill, Percent, Px};

    use crate::view::{IntoView, widget};
    use crate::{
        AppContext, DocumentId, LayoutViewport, MutationQueue, ResponsiveAxis, ResponsiveContainer,
        ResponsiveRule, ScrollAxes, ScrollView, Stack,
    };

    /// A card that is taller wide than narrow, in a scroll area just too
    /// short for the tall one: the bar it calls for makes it narrow, which
    /// would do without the bar. It is arranged as it is beside the bar.
    #[test]
    fn a_size_rule_does_not_chase_the_scrollbar_it_calls_for() {
        for (share, widths) in [(100.0, 300..360), (50.0, 600..720)] {
            let document = DocumentId::new(1).unwrap();
            let mut cx = AppContext::new();
            let view = cx
                .mount_view_root(document, move || {
                    let area = ScrollView::new(ScrollAxes::Vertical)
                        .style(Stack::fill_column(0.0).node_style())
                        .clear_scrollbar_lane();
                    let card = Stack::column(0.0).with_layout(|layout| {
                        layout.width = Some(Fill);
                        layout.height = Some(Px(120.0));
                        layout.flex_shrink = Some(0.0);
                    });
                    let place = Stack::column(0.0).with_layout(move |layout| {
                        layout.width = Some(Percent(share));
                        layout.flex_shrink = Some(0.0);
                    });
                    widget(area)
                        .children(widget(place).children(widget(card)))
                        .into_any()
                })
                .unwrap();
            cx.flush_reactive().unwrap();
            let below = |cx: &AppContext, id| cx.world().node(id).unwrap().children[0];
            let place = below(&cx, view.roots()[0]);
            let card = below(&cx, place);
            let rule = ResponsiveRule::new(ResponsiveContainer::Parent, ResponsiveAxis::Width)
                .below(320.0, |layout| layout.height = Some(Px(60.0)));
            let mut queue = MutationQueue::new();
            queue.set_responsive(card, Some(Arc::new(rule)));
            cx.commit_mutations(queue).unwrap();

            let mut settle = |width: f32| {
                let mut last = None;
                for pass in 0..10 {
                    cx.begin_frame_profile();
                    cx.layout_document(document, LayoutViewport::new(width, 100.0))
                        .unwrap();
                    cx.finish_frame_profile();
                    let card = cx.world().component_layout_box(card).unwrap();
                    let now = Some((card.width, card.height));
                    assert!(pass < 6 || now == last, "{width}: {last:?} then {now:?}");
                    last = now;
                }
                last.unwrap()
            };
            let widening: Vec<_> = widths.clone().map(|width| settle(width as f32)).collect();
            let mut narrowing: Vec<_> = widths
                .clone()
                .rev()
                .map(|width| settle(width as f32))
                .collect();
            narrowing.reverse();
            if share == 100.0 {
                assert_eq!(widening, narrowing);
            }
            for height in [60.0, 120.0] {
                assert!(widening.iter().any(|card| card.1 == height));
            }
        }
    }
}
