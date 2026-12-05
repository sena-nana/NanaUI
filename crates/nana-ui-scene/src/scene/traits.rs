//! What the scene's generic passes have to know about a record that is not
//! how it is drawn, classified once.
//!
//! Ancestor state, projection, clip chains, paint order and groups keep
//! asking the same few questions of a record: do its children hang from
//! different visual branches, does its parent's overflow cut it, does it clip
//! each child differently, does it bound the stacking of what mounts on it,
//! is its record on the page, is it `fixed`, does its clip chain leave its
//! parent. They answer by recognising components (a triggered menu, a modal
//! frame, a workspace resize handle) and by reading styles where they stand.
//! [`SceneTraits`] is those answers, computed from the record itself by
//! [`SceneTraits::of`] and kept beside the scene's nodes
//! ([`super::SceneNodes::traits`]), which brings it up to date wherever a
//! record is written: an insert, a removal, a move given to a kept record.
//!
//! Like the runtime's `NodeSpace`, only what a node's own record decides is
//! here: nothing a change above it could alter, so no write visits a
//! subtree. It is a type of the scene's own rather than more bits of
//! `NodeSpace`: that one classifies a `NodeRecord` (resolved style, the
//! visual handle) for hit testing and accessibility and never leaves the
//! runtime, where this classifies the extracted record (source style, the
//! visual's paint output, the layout result's clip parent), which the scene
//! also takes from producers that are no `UiWorld`.
//!
//! This is the shadow run. The predicates decide as they did; where one is
//! consulted, [`shadow`] asserts in a debug build that the classification of
//! the very record it was asked about says the same, and
//! [`super::UiScene::check_scene_traits`] asserts after each delta that what
//! is kept for every record the delta wrote is its classification. Together
//! they say that the kept bit answers as the predicate does.

use nana_ui_runtime::NodeKind;
use nana_ui_runtime::scene_contract::{ExtractedNode, WidgetFloatingOverlayKind};

/// The classification ([module docs](self)): a set of bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) struct SceneTraits(u8);

impl SceneTraits {
    /// Its children hang from different visual branches: some draw its own
    /// content, the rest hang from a surface it floats (a triggered menu:
    /// the trigger content against the items of the hanging surface). Its
    /// presentation layers are that surface's, not its own box's.
    pub(super) const SPLITS_CHILDREN: Self = Self(1 << 0);
    /// Its parent's overflow does not cut it (a workspace resize handle,
    /// which straddles the edge of the region it resizes).
    pub(super) const DROPS_PARENT_CLIP: Self = Self(1 << 1);
    /// The clip it hands a child depends on which child it is (a modal
    /// frame: its body's subtree is cut to the body, the rest to the
    /// surface). Only whether: the boxes it cuts to are the record's.
    pub(super) const CLIPS_PER_CHILD: Self = Self(1 << 2);
    /// It bounds the stacking of overlays mounted on it
    /// (`OverlayMount::NearestModal` resolves to it), so it owns the order
    /// of what it holds as a stacking context does (a modal frame).
    pub(super) const STACKING_BOUNDARY: Self = Self(1 << 3);
    /// Its record -- its component geometry, and so its primitives -- is in
    /// page coordinates rather than its own.
    pub(super) const ON_PAGE: Self = Self(1 << 4);
    /// `position: fixed`, by its source style.
    pub(super) const FIXED: Self = Self(1 << 5);
    /// It is not `fixed`, and takes clips and scroll from a node other than
    /// its parent (an absolute box escaping to the clip parent its layout
    /// result names). A move replaces that result, so it classifies again.
    pub(super) const ESCAPES_CLIP: Self = Self(1 << 6);

    /// The classification of `node`, from its own record.
    pub(super) fn of(node: &ExtractedNode) -> Self {
        let mut bits = 0;
        if let Some(paint) = node.widget_paint.as_deref() {
            if paint
                .floating_overlay
                .as_ref()
                .is_some_and(|overlay| overlay.kind == WidgetFloatingOverlayKind::TriggeredSurface)
            {
                bits |= Self::SPLITS_CHILDREN.0;
            }
            if paint.modal_frame.is_some() {
                bits |= Self::CLIPS_PER_CHILD.0 | Self::STACKING_BOUNDARY.0;
            }
            if paint.geometry_on_page {
                bits |= Self::ON_PAGE.0;
            }
        }
        if matches!(
            node.kind.as_ref(),
            NodeKind::Element { tag } if tag == "workspace-resize-handle"
        ) {
            bits |= Self::DROPS_PARENT_CLIP.0;
        }
        if node.source_style.layout.position == nana_ui_core::PositionSpec::Fixed {
            bits |= Self::FIXED.0;
        } else if node
            .extracted_layout
            .is_some_and(|layout| layout.clip_parent != node.parent)
        {
            // A record without a layout result hangs from its parent.
            bits |= Self::ESCAPES_CLIP.0;
        }
        Self(bits)
    }

    /// Whether every bit of `other` is set.
    pub(super) const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// No bit is set: what most records are, and what is not kept.
    pub(super) const fn is_empty(self) -> bool {
        self.0 == 0
    }
}

/// `legacy`, the answer a predicate gave of `node`, having checked that
/// `bit` of `node`'s classification agrees.
#[inline]
#[track_caller]
pub(super) fn shadow(node: &ExtractedNode, bit: SceneTraits, legacy: bool) -> bool {
    debug_assert!(
        SceneTraits::of(node).contains(bit) == legacy,
        "{:?}: its classification {:?} disagrees with the predicate for {bit:?}, which says {legacy}",
        node.id,
        SceneTraits::of(node)
    );
    legacy
}

/// Whether `node` is `position: fixed`.
#[inline]
#[track_caller]
pub(super) fn is_fixed(node: &ExtractedNode) -> bool {
    shadow(
        node,
        SceneTraits::FIXED,
        node.source_style.layout.position == nana_ui_core::PositionSpec::Fixed,
    )
}

impl super::UiScene {
    /// What the scene keeps as the classification of each of `written` --
    /// the records a delta inserted, moved or removed -- is what
    /// [`SceneTraits::of`] makes of the record it now holds, and nothing is
    /// kept for one it no longer holds. Every delta, whatever the scene's
    /// size: it costs what the delta wrote.
    ///
    /// A scene small enough to audit ([`super::audit::RETAINED_AUDIT_LIMIT`])
    /// is checked whole as well: every record's classification is the one
    /// kept, and nothing is kept for an id the scene holds no record of,
    /// whether or not this delta wrote it.
    #[cfg(debug_assertions)]
    pub(super) fn check_scene_traits(&self, written: &[nana_ui_runtime::StableNodeId]) {
        for &id in written {
            let derived = self
                .nodes
                .get(&id)
                .map(|node| SceneTraits::of(node))
                .unwrap_or_default();
            assert_eq!(
                self.nodes.traits(id),
                derived,
                "{id:?}: the classification kept for it is not its record's"
            );
        }
        if self.nodes.len() > super::audit::RETAINED_AUDIT_LIMIT {
            return;
        }
        for (&id, node) in self.nodes.iter() {
            assert_eq!(
                self.nodes.traits(id),
                SceneTraits::of(node),
                "{id:?}: the classification kept for it is not its record's"
            );
        }
        for id in self.nodes.classified() {
            assert!(
                self.nodes.contains_key(&id),
                "{id:?}: a classification is kept for a record the scene does not hold"
            );
        }
    }
}
