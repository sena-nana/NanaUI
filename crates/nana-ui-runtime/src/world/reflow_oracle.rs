//! The cold reflow oracle the incremental-reflow gates share (Issue #259),
//! and the plumbing their fixtures share: ids and styles, a builder that
//! hands out ids in order, the product frame, and what the last layout pass
//! reached.
//!
//! An incremental frame is correct when the same canonical inputs laid out
//! from nothing give the same geometry. [`assert_matches_cold`] compares two
//! contexts built from the same inputs, one driven through incremental
//! frames and one laid out once: every box, every published result (bounds,
//! baselines, fragments, overflow, scroll extent, containing block and the
//! rest of [`crate::LayoutResult::geometry_eq`]), every hit entry and every
//! accessibility bound and clip.
//!
//! The per-pass guard in `layout_engine::verify` checks boxes after every
//! retained pass; this oracle checks what a pass publishes, against a world
//! that never ran an incremental frame, so state a pass keeps between frames
//! (shaped text, plans, retained sizes) cannot hide in both sides.

#![cfg(test)]

use std::collections::HashSet;
use std::sync::Arc;

use nana_ui_core::{FlexDirection, InvalidationKind, LayoutStyle, LengthSpec};

pub(super) use super::cold_match::assert_matches_cold;
use super::product_frame::frame;
pub(super) use super::product_frame::{FrameStats, bundled_face_shaper, product_frame};
use super::{DocumentId, NodeKind, StableNodeId};
use crate::{
    AppContext, LayoutViewport, MutationQueue, NanaTextEngineShaper, NodeStyle, TextContent,
};

pub(super) fn node(value: u64) -> StableNodeId {
    StableNodeId::new(value).unwrap()
}

pub(super) fn styled(layout: LayoutStyle) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(layout),
        ..NodeStyle::default()
    }
}

/// A column `width` wide, or as wide as what it holds.
pub(super) fn column(width: Option<f32>) -> LayoutStyle {
    LayoutStyle {
        width: width.map(LengthSpec::Px),
        direction: Some(FlexDirection::Column),
        ..LayoutStyle::default()
    }
}

/// A fixed `width` x `height` row.
pub(super) fn fixed(width: f32, height: f32) -> LayoutStyle {
    LayoutStyle {
        width: Some(LengthSpec::Px(width)),
        height: Some(LengthSpec::Px(height)),
        direction: Some(FlexDirection::Row),
        ..LayoutStyle::default()
    }
}

/// Cards in a group of [`Builder::filler`].
pub(super) const FILLER_CARDS: u64 = 10;
/// Nodes in a group of [`Builder::filler`]: the group, each card and its
/// label.
pub(super) const FILLER_GROUP_NODES: u64 = 1 + 2 * FILLER_CARDS;

/// One document's nodes, ids handed out in order.
pub(super) struct Builder {
    pub(super) queue: MutationQueue,
    document: DocumentId,
    next: u64,
}

impl Builder {
    /// A document node at id `first`; the nodes after it take the ids that
    /// follow.
    pub(super) fn new(document: DocumentId, first: u64) -> (Self, StableNodeId) {
        let mut builder = Self {
            queue: MutationQueue::new(),
            document,
            next: first,
        };
        let root = builder.take();
        builder.queue.create(root, document, NodeKind::Document);
        (builder, root)
    }

    /// [`Self::new`], and a page column `width` wide under the document.
    pub(super) fn page(document: DocumentId, first: u64, width: f32) -> (Self, StableNodeId) {
        let (mut builder, root) = Self::new(document, first);
        let page = builder.element(root, column(Some(width)));
        (builder, page)
    }

    fn take(&mut self) -> StableNodeId {
        self.next += 1;
        node(self.next - 1)
    }

    /// An element with no parent yet. Until it is inserted it is a root of
    /// the document, laid out and painted as one; one meant to stay out of
    /// the tree is detached as well.
    pub(super) fn detached(&mut self, layout: LayoutStyle) -> StableNodeId {
        let id = self.take();
        self.queue
            .create(id, self.document, NodeKind::Element { tag: "div".into() });
        self.queue.set_style(id, styled(layout));
        id
    }

    pub(super) fn element(&mut self, parent: StableNodeId, layout: LayoutStyle) -> StableNodeId {
        let id = self.take();
        self.queue
            .create(id, self.document, NodeKind::Element { tag: "div".into() });
        self.queue.insert(parent, id, None);
        self.queue.set_style(id, styled(layout));
        id
    }

    pub(super) fn label(&mut self, parent: StableNodeId, value: &str) -> StableNodeId {
        let id = self.take();
        self.queue.create(id, self.document, NodeKind::Text);
        self.queue.insert(parent, id, None);
        self.queue.set_text(
            id,
            TextContent {
                value: value.into(),
            },
        );
        id
    }

    /// `groups` groups of [`FILLER_CARDS`] fixed 200x40 cards, each with the
    /// label "one".
    pub(super) fn filler(&mut self, parent: StableNodeId, groups: u64) {
        for _ in 0..groups {
            let group = self.element(parent, column(None));
            for _ in 0..FILLER_CARDS {
                let card = self.element(group, fixed(200.0, 40.0));
                self.label(card, "one");
            }
        }
    }
}

/// [`product_frame`], and the nodes every layout pass of it was seeded at.
pub(super) fn product_frame_seeded(
    context: &mut AppContext,
    document: DocumentId,
    viewport: LayoutViewport,
    shaper: &mut NanaTextEngineShaper,
) -> (FrameStats, HashSet<StableNodeId>) {
    let mut seeded = HashSet::new();
    let stats = frame(
        context,
        document,
        viewport,
        shaper,
        false,
        Some(&mut seeded),
        None,
    );
    (stats, seeded)
}

/// A product frame whose viewport changed: its first layout is the viewport
/// relayout, with the seeds the frame drained, as `RuntimeDocument::flush`
/// runs it.
pub(super) fn resize_frame(
    context: &mut AppContext,
    document: DocumentId,
    viewport: LayoutViewport,
    shaper: &mut NanaTextEngineShaper,
) -> FrameStats {
    frame(context, document, viewport, shaper, true, None, None)
}

/// A [`product_frame`] (after a viewport change when `resized`, as
/// [`resize_frame`]), and the accessibility work it drained: what a host
/// hands [`UiWorld::project_accessibility_delta`] to update its tree.
pub(super) fn accessible_frame(
    context: &mut AppContext,
    document: DocumentId,
    viewport: LayoutViewport,
    shaper: &mut NanaTextEngineShaper,
    resized: bool,
) -> crate::SystemWork {
    let mut drained = crate::SystemWork::default();
    frame(
        context,
        document,
        viewport,
        shaper,
        resized,
        None,
        Some(&mut drained),
    );
    drained
}

/// Whether the last layout pass of `id`'s document admitted it.
pub(super) fn admitted(context: &AppContext, id: StableNodeId) -> bool {
    context.layout_cause(id).is_some_and(|cause| !cause.pending)
}

/// Whether the last layout pass of `id`'s document measured it.
pub(super) fn measured(context: &AppContext, id: StableNodeId) -> bool {
    context
        .layout_cause(id)
        .filter(|cause| !cause.pending)
        .is_some_and(|cause| {
            cause
                .invalidation
                .kind
                .intersects(InvalidationKind::MEASURE)
        })
}

/// Nodes the last layout pass of `document` admitted to its frontier.
pub(super) fn admitted_nodes(context: &AppContext, document: DocumentId) -> HashSet<StableNodeId> {
    context
        .world()
        .document_order(document)
        .into_iter()
        .filter(|id| admitted(context, *id))
        .collect()
}
