mod accessibility;
mod animation;
mod block_reads;
mod child_numbering;
pub(crate) mod child_order;
mod clip_chain;
mod extraction;
pub use extraction::same_box;
mod focus_nav;
mod focus_scope;
mod geometry;
pub use geometry::{PROGRESS_GIRTH, range_value_thumb_height};
use nana_ui_core::sort::CompactSort as _;
mod hit_test;
pub(crate) use hit_test::overlay_connector_box;
pub use hit_test::{
    InputRegionBackground, WindowInteractionRegionBuilder, WindowInteractionRegionConfig,
};
mod cut_text;
mod focus_state;
mod hierarchy;
mod i18n;
mod input;
mod layout_boxes;
mod layout_inputs;
mod layout_invalidation;
mod layout_results;
mod motion;
mod mutation;
mod overlay_index;
pub(crate) mod page_origins;
mod presence;
pub(crate) mod presentation;
mod system_work;
mod viewport_env;
pub use i18n::{LocaleGenerations, LocaleScope};
mod reorder_motion;
pub use reorder_motion::{REORDER_PREVIEW_Z_INDEX, ReorderMotionDrag};
mod replaced;
mod responsive;
pub use block_reads::BlockExtentReads;
pub use replaced::{ReplacedMetadata, ReplacedResource};
pub use text::{
    EditorFrame, TextDisplaySpan, TextDisplaySpanKind, TextDisplayView, normalize_text_inlays,
};
pub(crate) mod content_parts;
pub(crate) mod inline_content;
mod scroll_bounds;
mod settled_width;
mod sticky;
mod style;
mod style_pairs;
mod subsystems;
mod text;
mod theme_inspect;
mod theme_scope;
use hit_test::*;
use subsystems::*;
use text::*;
pub use theme_inspect::{
    LastThemeInvalidation, ThemeDependencySummary, ThemeInteractionState, ThemeInvalidationTrigger,
    ThemeNodeInspection, ThemeNodeInvalidationStatus, ThemeResolvedToken, ThemeScopeChainEntry,
    ThemeTraceLayer, ThemeTransitionSource,
};

use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    fmt,
    mem::size_of,
    sync::Arc,
    time::Duration,
};

use nana_ui_core::{
    InvalidationKind, InvalidationReason, LayoutDependencyFootprint, LayoutInvalidation,
    LayoutInvalidationSource, LayoutStyle, LayoutStyleChange, LengthSpec, PointerEventsSpec,
    PositionSpec, SemanticColorRole, SemanticPalette, StyleModelRef, ThemeAppearance,
    ThemeWorkCounters,
};

use crate::{
    AccessibilityDelta, AccessibilityLive, AccessibilityNode, AccessibilityRole,
    AccessibilityState, AnimationFrame, AnimationId, AnimationSpec, ComponentTypeId, ComputedStyle,
    EventListeners, EventRoute, ExtractedMove, ExtractedNode, ExtractedStyle, ExtractedTextSpan,
    HighlightRequest, ImeComposition, InteractionState, LayoutBox, LayoutInput, MotionWorkCounters,
    MountState, MutationQueue, NodeStyle, OverlayHostState, PointerCaptureChange, SceneGpuNode,
    ScrollMetrics, ScrollOffset, TextContent, TextMetrics, TextPresentation, TextPresenter,
    TextShaper, TextVerticalAlignment, UiMutation, WorkCounters,
    animation::ActiveAnimation,
    components::{
        EmptyStateTextPresentation, TextColorSwatchSpan, TextEditorRenderOptions,
        TextGitGutterMark, TextGitMark, TextGitMarkKind, TextInputPresentation, TextMatchMark,
        TextMatchMarker, TextMatchSpan, TextOverlayMetrics, TextSwatchMark, TextWhitespaceKind,
        TextWhitespaceMark,
    },
    schedule::{DirtyMask, SystemWork, push_work},
    store::{Hierarchy, NodeRecord, NodeStore, ResolvedStyle, intern_empty_children},
    text_editing::clamp_boundary,
};
/// `index` as a child records it: numbers wrap, and a list is far shorter
/// than they are wide.
fn child_number(index: usize) -> u32 {
    index as u32
}

pub use nana_ui_scene_ir::{BuildIdHasher, IdHasher, NodeKind, NodeMap, NodeSet, StableNodeId};

pub(crate) use crate::store::{
    PublishedLayoutExt, PublishedLayoutMeta, PublishedRareGeometry, TEXT_SOURCE_MAX_LEN,
    TEXT_SOURCE_MISSING, TEXT_SOURCE_NONE_SENTINEL,
};

struct OwnLayoutBuild {
    result: crate::LayoutResult,
    deps_hash: u64,
    single_text_source: u32,
    text_box: LayoutBox,
    has_extra_parts: bool,
    fixed_or_clips: bool,
}

fn hash_dependencies(deps: &[StableNodeId]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    hash ^= deps.len() as u64;
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    for &id in deps {
        hash ^= id.get();
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Where the content-box part goes among a result's own `parts`: after its
/// text part, when it has one.
fn content_part_index(parts: &[crate::LayoutPart]) -> usize {
    usize::from(
        parts
            .first()
            .is_some_and(|part| part.kind == crate::LayoutPartKind::TextContent),
    )
}

#[derive(Default)]
struct ResultScratch {
    parts: Vec<crate::LayoutPart>,
    dependencies: Vec<StableNodeId>,
    /// The own fragments and parts at the origin, the content-box part left
    /// out, for the placement to place.
    own_fragments: Vec<crate::LayoutFragment>,
    own_parts: Vec<crate::LayoutPart>,
    /// The slices this publish built last, shared by the results equal to
    /// them: a result is in its own coordinates and holds only its own
    /// geometry, so boxes alike in size (the cells of a row, the rows of a
    /// list) hold equal parts and fragments.
    shared_parts: RecentSlices<crate::LayoutPart>,
    shared_fragments: RecentSlices<crate::LayoutFragment>,
}

/// The last few slices handed out, so an equal one is shared instead of
/// allocated again. A slice is never written once shared, so sharing it
/// is invisible to its readers.
struct RecentSlices<T> {
    recent: [Option<Arc<[T]>>; RECENT_SLICES],
    next: usize,
}

const RECENT_SLICES: usize = 4;

impl<T> Default for RecentSlices<T> {
    fn default() -> Self {
        Self {
            recent: std::array::from_fn(|_| None),
            next: 0,
        }
    }
}

impl<T: Clone + PartialEq> RecentSlices<T> {
    /// `items` as a shared slice: an empty one allocates nothing, and one
    /// equal to a recent slice is that slice.
    fn share(&mut self, items: &[T]) -> Arc<[T]> {
        if items.is_empty() {
            return Arc::default();
        }
        if let Some(kept) = self.recent.iter().flatten().find(|kept| ***kept == *items) {
            return Arc::clone(kept);
        }
        let made: Arc<[T]> = Arc::from(items);
        self.recent[self.next] = Some(Arc::clone(&made));
        self.next = (self.next + 1) % RECENT_SLICES;
        made
    }
}

impl ResultScratch {
    fn clear(&mut self) {
        self.parts.clear();
        self.dependencies.clear();
        self.own_fragments.clear();
        self.own_parts.clear();
    }
}

/// `items` as a shared slice; an empty one allocates nothing.
fn shared_slice<T: Clone>(items: &[T]) -> Arc<[T]> {
    if items.is_empty() {
        Arc::default()
    } else {
        Arc::from(items)
    }
}

fn sorted_unique(mut ids: Vec<StableNodeId>) -> Vec<StableNodeId> {
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// See [`UiWorld::is_scroll_container`].
fn scroll_container(
    layout: &nana_ui_core::LayoutStyle,
    widget_visual: Option<&crate::WidgetVisualHandle>,
) -> bool {
    layout.overflow_x.scrolls()
        || layout.overflow_y.scrolls()
        || widget_visual.is_some_and(|w| w.is(crate::VisualRole::SCROLL_CONTAINER))
}

/// See [`UiWorld::overflow_contained_axes`].
fn overflow_contained_axes(
    layout: &nana_ui_core::LayoutStyle,
    widget_visual: Option<&crate::WidgetVisualHandle>,
) -> [bool; 2] {
    if scroll_container(layout, widget_visual) {
        [true, true]
    } else {
        [layout.overflow_x.clips(), layout.overflow_y.clips()]
    }
}

/// Deepest retained tree the frame pipeline accepts.
///
/// Style resolution walks ancestors, layout and hit-test walk descendants, and
/// paint walks the scene: all recursive. Tree shape comes from application
/// input and is not trustworthy, so the bound is enforced once where the tree is
/// written. Real UIs nest one to two orders of magnitude below this.
pub const MAX_TREE_DEPTH: usize = 512;

/// Most splits a panel layout nests: a [`crate::DockNode`],
/// [`crate::PaneTreeNode`] or [`crate::AreaNode`] tree. Each split halves a
/// pane, so a useful layout stays far inside this. A split the framework
/// makes (a dock drop, [`crate::AreaLayoutModel::split`]) past it is refused;
/// a layout this deep still saves and restores through `serde_json`, which
/// reads at most 128 levels, so no layout the framework reads back is deeper
/// than about twice this. The walks over a layout recurse by its depth and
/// are tested at it on a 512 KiB stack. A deeper tree an application builds
/// itself is folded to this depth as the framework takes it in (the
/// components' constructors, and every create and update of a `Dock`,
/// `PaneTree` or `AreaLayout`): a dock keeps every item, in one tab group;
/// a pane tree or area layout keeps the first pane or area of each folded
/// split.
pub const MAX_SPLIT_DEPTH: usize = 64;

/// Retired node IDs, stored as coalesced inclusive runs.
///
/// Retirement is permanent: a stale handle must never alias a node created
/// later. The ID allocator ([`crate::AppContext`]) is
/// strictly monotonic, so churning a list retires consecutive IDs. Keeping runs
/// instead of one entry per ID bounds the ledger by the number of gaps in the
/// allocation stream rather than by every node ever destroyed, with identical
/// membership semantics.
#[derive(Debug, Default)]
struct RetiredIds {
    /// Sorted, disjoint, and never adjacent: `(start, end)` inclusive.
    runs: Vec<(u64, u64)>,
    len: usize,
}

impl RetiredIds {
    /// Index of the run containing `value`, or the insertion point.
    fn locate(&self, value: u64) -> Result<usize, usize> {
        self.runs.binary_search_by(|(start, end)| {
            if value < *start {
                std::cmp::Ordering::Greater
            } else if value > *end {
                std::cmp::Ordering::Less
            } else {
                std::cmp::Ordering::Equal
            }
        })
    }

    fn contains(&self, id: StableNodeId) -> bool {
        self.locate(id.get()).is_ok()
    }

    fn insert(&mut self, id: StableNodeId) {
        let value = id.get();
        let Err(index) = self.locate(value) else {
            return;
        };
        let joins_previous = index > 0 && self.runs[index - 1].1.checked_add(1) == Some(value);
        let joins_next =
            index < self.runs.len() && Some(self.runs[index].0) == value.checked_add(1);
        match (joins_previous, joins_next) {
            (true, true) => {
                self.runs[index - 1].1 = self.runs[index].1;
                self.runs.remove(index);
            }
            (true, false) => self.runs[index - 1].1 = value,
            (false, true) => self.runs[index].0 = value,
            (false, false) => self.runs.insert(index, (value, value)),
        }
        self.len += 1;
    }

    fn len(&self) -> usize {
        self.len
    }

    /// Stored runs. This is the ledger's real memory cost.
    fn runs(&self) -> usize {
        self.runs.len()
    }
}

/// Stable document/window ownership boundary.
///
/// An application takes one per document from [`Self::allocate`]; a fixed
/// number through [`Self::new`] is for tests and fixtures that name their
/// documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DocumentId(u64);

/// First id [`DocumentId::allocate`] hands out: above any number a test or
/// fixture writes by hand.
const FIRST_ALLOCATED_DOCUMENT: u64 = 1 << 16;
static NEXT_DOCUMENT: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(FIRST_ALLOCATED_DOCUMENT);

impl DocumentId {
    pub const fn new(value: u64) -> Option<Self> {
        if value == 0 { None } else { Some(Self(value)) }
    }

    /// An id no other call in this process returns.
    pub fn allocate() -> Self {
        Self(NEXT_DOCUMENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

// NodeKind re-exported above via nana_ui_scene_ir.

/// Whether a menu surface with `visual` hides its child `child`: a closed
/// surface hides its items, never the content that draws its trigger.
#[derive(Debug, Clone)]
struct HitEntry {
    id: StableNodeId,
    /// Shared authoritative child sequence at projection time. Pointer identity
    /// validates cached sibling ordinals without searching a wide parent.
    source_children: Arc<Vec<StableNodeId>>,
    /// The border box in the entry's own coordinates: at the origin, its
    /// size. Everything below is in that space too, `transform` mapping it
    /// to the space the walk reaches the entry in, [`Self::origin`] away
    /// from its parent's children.
    layout: LayoutBox,
    /// Where the box stands from its hit parent's origin, mapped through the
    /// linear part of what the parent hands its children: the one value a
    /// move of the box changes. The children of an entry that only moved
    /// keep theirs (relative geometry, stage 2). Zero under a perspective,
    /// which takes the offset into `transform` instead.
    origin: [f32; 2],
    /// Whether the entry reads geometry from beyond its own box and its hit
    /// parent's: an offset measured across frames, a component's or a
    /// sticky box's placement, an escaped bridge. A move of a box above it
    /// builds it again.
    pinned: bool,
    transform: [f32; 6],
    persp: [f32; 2],
    /// Whether the entry hands its children its own layout coordinates
    /// rather than the space `transform` maps them to: a box whose own 2D
    /// transform scales, rotates, skews or flips, with no perspective or 3D
    /// context on the way. Its children's entries then hold nothing of its
    /// transform or of anything above it, so a turn, a move or a resize of
    /// it (which moves its transform origin) builds its entry alone, and a
    /// box moved under it is the upright move of an ordinary entry. A query
    /// takes the point through the inverse of `transform` on the way down.
    local_children: bool,
    /// The scroll offset the index holds this entry's children at: the live
    /// one when it was built, moved by every scroll shift since. An entry
    /// built again in place over its children must find the live offset
    /// here, or a scroll the index has not taken yet would be lost.
    scroll: [f32; 2],
    /// Clips applied to this node's own hit (and therefore its subtree).
    self_clips: Vec<(LayoutBox, [f32; 6])>,
    /// Extra clips applied to descendants only (overflow / visual frames).
    child_clips: Vec<(LayoutBox, [f32; 6])>,
    /// Shape clips from `paint.clip_path`, kept in node-local coordinates so
    /// presentation transforms can be sampled at hit-test time.
    path_clips: Vec<crate::world::hit_test::HitPathClip>,
    z_index: i32,
    /// Whether the box opens a stacking context
    /// ([`crate::scene_contract::forms_stacking_context`]): what it holds is
    /// ordered inside it. A box with a `z-index` whose hit parent opens none
    /// is ordered above its parent, where the tree does not put it.
    stacking: bool,
    order: usize,
    hittable: bool,
    /// The box takes no pointer but tells its cut text
    /// ([`crate::VisualRole::TELLS_CUT_TEXT`]): only [`UiWorld::tip_test`]
    /// finds it, every other query passes through.
    tip: bool,
    menu: Option<LayoutBox>,
    /// A painter that decides which points of the box hit (Issue #217).
    painter: Option<Arc<PainterHit>>,
    /// The entry hangs from its clip parent, not its parent: an absolute box
    /// that escapes overflow containers (#201). Its sibling order then says
    /// nothing about where it paints among its new siblings, so a point it
    /// covers is ranked by paint order.
    escaped: bool,
    children: Vec<HitEntry>,
}

/// A node's latest recording, shared with its hit index entry so a
/// re-record — on a state, focus, theme or font change, whichever path
/// asked for it — reaches hit testing without the index being rebuilt.
type SharedRecording = Arc<std::sync::RwLock<Arc<crate::PaintRecording>>>;

/// One node's last recording and what it was recorded against.
#[derive(Debug)]
struct PaintCacheEntry {
    key: crate::custom_paint::PaintCacheKey,
    recording: Arc<crate::PaintRecording>,
    /// The same recording, for the hit index.
    latest: SharedRecording,
    /// What the painter's text was measured against — the node's resolved
    /// style and the host's font backend — when it measured any. Only then
    /// does a font or backend change re-record it.
    measured_text: Option<(
        Arc<crate::ComputedStyle>,
        Option<crate::text_node::TextBackendEpoch>,
    )>,
}

/// What a painted node's hit test asks: the painter's own answer, else the
/// recording's outline when the painter asked for that.
#[derive(Debug)]
struct PainterHit {
    painter: crate::NodePainter,
    recording: Option<SharedRecording>,
}

/// Per-pass cache of ancestor-chain answers. Extraction and hit-index share
/// most of each chain, so one walk fills every node on it.
#[derive(Default)]
struct AncestorMemo {
    live: HashMap<StableNodeId, bool>,
    inline_visible: HashMap<StableNodeId, bool>,
    /// Paint color filled this extract pass after a palette epoch change.
    color: HashMap<StableNodeId, [f32; 4]>,
    chain: Vec<StableNodeId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NodeSnapshot {
    pub id: StableNodeId,
    pub document: DocumentId,
    pub kind: NodeKind,
    pub parent: Option<StableNodeId>,
    pub children: Vec<StableNodeId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommitReport {
    pub generation: u64,
    pub mutations: usize,
    pub created: usize,
    pub inserted: usize,
    pub detached: usize,
    pub reparented: usize,
    pub despawned: usize,
}

impl CommitReport {
    /// A commit of `mutations` that changed nothing.
    pub(crate) const fn unchanged(generation: u64, mutations: usize) -> Self {
        Self {
            generation,
            mutations,
            created: 0,
            inserted: 0,
            detached: 0,
            reparented: 0,
            despawned: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiWorldError {
    DuplicateNode(StableNodeId),
    RetiredNode(StableNodeId),
    MissingNode(StableNodeId),
    CrossDocument {
        parent: StableNodeId,
        child: StableNodeId,
    },
    FocusDocument {
        document: DocumentId,
        target: StableNodeId,
    },
    PointerDocument {
        document: DocumentId,
        target: StableNodeId,
    },
    Cycle {
        parent: StableNodeId,
        child: StableNodeId,
    },
    /// Parenting `child` under `parent` would exceed [`MAX_TREE_DEPTH`]. Style
    /// resolution, layout, hit-test and paint all recurse over the retained
    /// tree, so the depth bound is enforced where the tree is written rather
    /// than re-checked in every walk.
    TreeTooDeep {
        parent: StableNodeId,
        child: StableNodeId,
        depth: usize,
    },
    InvalidBefore {
        parent: StableNodeId,
        before: StableNodeId,
    },
    /// A [`UiMutation::ReorderChildren`] whose order is not `parent`'s
    /// children, each once.
    InvalidChildOrder {
        parent: StableNodeId,
    },
    InvalidStyle(StableNodeId),
    InvalidText(StableNodeId),
    InvalidLayout(StableNodeId),
    InvalidScrollOffset(StableNodeId),
    InvalidScrollMetrics(StableNodeId),
    InvalidIme(StableNodeId),
    InvalidCustomRender(StableNodeId),
    InvalidEventListener(StableNodeId),
    InvalidWidgetVisual(StableNodeId),
    InvalidInlineContent(StableNodeId),
    InlineTextEngineRequired(StableNodeId),
    InvalidOverlayHost(StableNodeId),
    NotFocusable(StableNodeId),
    NotPointerInteractive(StableNodeId),
    NotFocused(StableNodeId),
    PointerCaptureMismatch {
        pointer_id: u64,
        target: StableNodeId,
    },
    InvalidAnimation(AnimationId),
    MissingAnimation(AnimationId),
    InvalidTextInput(StableNodeId),
    MissingTextInput(StableNodeId),
    InvalidHighlightRequest(StableNodeId),
    InvalidPresenter,
    DuplicatePresenter(String),
    /// A replaced resource reported a natural size that is not a finite,
    /// non-negative width and height.
    InvalidReplacedMetadata,
    /// A responsive rule whose breakpoints are not finite and ascending, or
    /// that has more than the bounded number of them.
    InvalidResponsiveRule(StableNodeId),
}

impl fmt::Display for UiWorldError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateNode(id) => write!(formatter, "node {} already exists", id.get()),
            Self::RetiredNode(id) => write!(formatter, "node {} was retired", id.get()),
            Self::MissingNode(id) => write!(formatter, "node {} does not exist", id.get()),
            Self::CrossDocument { parent, child } => write!(
                formatter,
                "cannot parent node {} under node {} from another document",
                child.get(),
                parent.get()
            ),
            Self::FocusDocument { document, target } => write!(
                formatter,
                "node {} does not belong to document {}",
                target.get(),
                document.get()
            ),
            Self::PointerDocument { document, target } => write!(
                formatter,
                "pointer target {} does not belong to document {}",
                target.get(),
                document.get()
            ),
            Self::Cycle { parent, child } => write!(
                formatter,
                "parenting node {} under node {} would create a cycle",
                child.get(),
                parent.get()
            ),
            Self::TreeTooDeep {
                parent,
                child,
                depth,
            } => write!(
                formatter,
                "parenting node {} under node {} would reach depth {depth}, past the {MAX_TREE_DEPTH} limit",
                child.get(),
                parent.get()
            ),
            Self::InvalidBefore { parent, before } => write!(
                formatter,
                "node {} is not a child of parent {}",
                before.get(),
                parent.get()
            ),
            Self::InvalidChildOrder { parent } => write!(
                formatter,
                "the order given for the children of node {} is not its children, each once",
                parent.get()
            ),
            Self::InvalidStyle(id) => write!(formatter, "node {} has an invalid style", id.get()),
            Self::InvalidInlineContent(id) => write!(
                formatter,
                "node {} has invalid inline content or atomic children",
                id.get()
            ),
            Self::InlineTextEngineRequired(id) => write!(
                formatter,
                "mixed inline node {} requires the nana-text layout engine",
                id.get()
            ),
            Self::InvalidText(id) => {
                write!(formatter, "node {} has invalid text metrics", id.get())
            }
            Self::InvalidLayout(id) => {
                write!(formatter, "node {} has an invalid layout box", id.get())
            }
            Self::InvalidScrollOffset(id) => {
                write!(formatter, "node {} has an invalid scroll offset", id.get())
            }
            Self::InvalidScrollMetrics(id) => {
                write!(formatter, "node {} has invalid scroll metrics", id.get())
            }
            Self::InvalidIme(id) => write!(formatter, "node {} has an invalid IME range", id.get()),
            Self::InvalidCustomRender(id) => {
                write!(
                    formatter,
                    "node {} has invalid custom render content",
                    id.get()
                )
            }
            Self::InvalidReplacedMetadata => {
                write!(
                    formatter,
                    "a replaced resource reported an invalid natural size"
                )
            }
            Self::InvalidResponsiveRule(id) => {
                write!(
                    formatter,
                    "node {} has a responsive rule with invalid breakpoints",
                    id.get()
                )
            }
            Self::InvalidEventListener(id) => {
                write!(
                    formatter,
                    "node {} has an invalid event listener name",
                    id.get()
                )
            }
            Self::InvalidWidgetVisual(id) => {
                write!(
                    formatter,
                    "node {} has invalid widget visual state",
                    id.get()
                )
            }
            Self::InvalidOverlayHost(id) => {
                write!(formatter, "node {} has an invalid active overlay", id.get())
            }
            Self::NotFocusable(id) => write!(formatter, "node {} cannot receive focus", id.get()),
            Self::NotPointerInteractive(id) => {
                write!(formatter, "node {} cannot receive pointer input", id.get())
            }
            Self::NotFocused(id) => write!(formatter, "node {} is not focused", id.get()),
            Self::PointerCaptureMismatch { pointer_id, target } => write!(
                formatter,
                "pointer {pointer_id} is not captured by node {}",
                target.get()
            ),
            Self::InvalidAnimation(id) => write!(formatter, "animation {} is invalid", id.get()),
            Self::MissingAnimation(id) => {
                write!(formatter, "animation {} is not active", id.get())
            }
            Self::InvalidTextInput(id) => {
                write!(formatter, "node {} has invalid text input state", id.get())
            }
            Self::MissingTextInput(id) => {
                write!(formatter, "node {} has no text input state", id.get())
            }
            Self::InvalidHighlightRequest(id) => {
                write!(
                    formatter,
                    "node {} has an invalid highlight request",
                    id.get()
                )
            }
            Self::InvalidPresenter => formatter.write_str("presenter name must not be empty"),
            Self::DuplicatePresenter(name) => {
                write!(formatter, "presenter `{name}` is already registered")
            }
        }
    }
}

impl std::error::Error for UiWorldError {}

#[derive(Debug, Clone)]
struct PlannedNode {
    document: DocumentId,
    parent: Option<StableNodeId>,
    children: Vec<StableNodeId>,
}

/// Which device the input being routed came from, for `:focus-visible`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputModality {
    Keyboard,
    Pointer,
    Gamepad,
    Programmatic,
}

/// The work counters a world keeps: the last drain's, the frame's being
/// accumulated, and two sets counted between drains. Boxed in [`UiWorld`].
#[derive(Default)]
struct WorldCounters {
    last_counters: WorkCounters,
    frame_counters: WorkCounters,
    /// What the layout mutation authority classified since the last fold.
    /// An effective-equivalent write dirties nothing, so its count cannot
    /// wait for a non-empty drain to be seen.
    pending_layout_invalidations_counted: WorkCounters,
    /// What changes made between frames cost, counted when they were made.
    /// Their cost belongs to the frame that resolves them: these wait for
    /// that frame's first drain, not for the start of the frame.
    pending_drain_counts: WorkCounters,
}

/// Single-entry caches a code editor's presentation reads through `&self`.
#[derive(Default)]
struct EditorPresentationCaches {
    /// minimap 行长单条缓存（原始值 → 每逻辑行非空白字符数）。存于
    /// `RefCell` 供 `&self` 的 presentation 构建路径读写。
    minimap_line_lengths: RefCell<Option<(crate::TextValue, Vec<u32>)>>,
    /// 括号配对着色单条缓存（原始值 → 配对/未配对 span 表）。值未变
    /// （纯光标/选区同步）时复用上一次 O(n) 单趟栈扫描结果。存于
    /// `RefCell` 供 `&self` 的 presentation 构建路径读写。
    bracket_color_spans: RefCell<Option<(crate::TextValue, Arc<[(usize, usize, usize)]>)>>,
}

/// Explicit cause passed when marking `INPUT` dirtiness, replacing global mode flags.
#[derive(Clone, Copy)]
enum MarkOrigin {
    General,
    LayoutMove,
    Scroll,
}

/// The sole authoritative retained identity and hierarchy store.
pub struct UiWorld {
    input: input::WorldInputState,
    nodes: NodeStore,
    tree: WorldTree,
    invalidation: Box<WorldInvalidation>,
    motion: Box<WorldMotion>,
    text: Box<WorldText>,
    hit_index: WorldHitIndex,
    scroll: WorldScroll,
    overlays_a11y: Box<WorldOverlaysA11y>,
    /// Bumped on `SetTheme`; extract and reactive theme checks read this directly.
    pub(crate) palette_epoch: u64,
    /// Shared text engine installed by host formatting/shaping for rich-text painters.
    pub(crate) paint_text_engine: Option<nana_text::SharedTextEngine>,
}

const _: () = assert!(std::mem::size_of::<UiWorld>() < 4096);

impl Default for UiWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl UiWorld {
    pub(crate) fn nodes(&self) -> &NodeStore {
        &self.nodes
    }

    pub(crate) fn nodes_mut(&mut self) -> &mut NodeStore {
        &mut self.nodes
    }

    pub(crate) fn take_window_cursor_dirty(&mut self) -> bool {
        std::mem::take(&mut self.invalidation.cursor_style_dirty)
    }

    pub fn new() -> Self {
        Self {
            input: input::WorldInputState::default(),
            nodes: NodeStore::new(),
            tree: WorldTree::default(),
            invalidation: Box::default(),
            motion: Box::default(),
            text: Box::default(),
            hit_index: WorldHitIndex::default(),
            scroll: WorldScroll::default(),
            overlays_a11y: Box::default(),
            palette_epoch: 1,
            paint_text_engine: None,
        }
    }

    pub(crate) fn with_world_vec_cache<T: Send + 'static, R>(
        &self,
        f: impl FnOnce(&mut Vec<T>) -> R,
    ) -> R {
        let mut caches = self.invalidation.caches.borrow_mut();
        let entry = caches
            .entry(std::any::TypeId::of::<Vec<T>>())
            .or_insert_with(|| Box::new(Vec::<T>::new()));
        let vec = entry
            .as_any_mut()
            .downcast_mut::<Vec<T>>()
            .expect("WorldCache Vec type mismatch");
        f(vec)
    }

    pub(in crate::world) fn motion_attachment<T: 'static>(&self) -> Option<&T> {
        self.motion
            .attachments
            .get(&std::any::TypeId::of::<T>())
            .and_then(|att| att.as_any().downcast_ref::<T>())
    }

    pub(in crate::world) fn motion_attachment_mut<
        T: subsystems::MotionAttachment + Default + 'static,
    >(
        &mut self,
    ) -> &mut T {
        self.motion
            .attachments
            .entry(std::any::TypeId::of::<T>())
            .or_insert_with(|| Box::new(T::default()))
            .as_any_mut()
            .downcast_mut::<T>()
            .expect("MotionAttachment type mismatch")
    }

    pub(in crate::world) fn forget_motion_attachments(&mut self, id: StableNodeId) {
        for att in self.motion.attachments.values_mut() {
            att.forget_node(id);
        }
    }

    #[inline]
    pub(in crate::world) fn has_visual_role(&self, role: crate::VisualRole) -> bool {
        let mut bits = role.bits();
        while bits != 0 {
            let bit = bits.trailing_zeros() as usize;
            bits &= bits - 1;
            if self.invalidation.visual_role_counts[bit] != 0 {
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    #[inline]
    pub(in crate::world) fn visual_role_count(&self, role: crate::VisualRole) -> usize {
        debug_assert_eq!(role.bits().count_ones(), 1);
        self.invalidation.visual_role_counts[role.bits().trailing_zeros() as usize]
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn contains(&self, id: StableNodeId) -> bool {
        self.nodes.contains(id)
    }

    /// Hide the carets of `carets` for the blink, showing any other one it
    /// hid. Each editor that changes is drawn again; no text or layout work.
    pub(crate) fn set_hidden_carets(&mut self, carets: &[StableNodeId]) {
        if self.text.hidden_carets == carets {
            return;
        }
        let previous = std::mem::replace(&mut self.text.hidden_carets, carets.to_vec());
        for id in previous.into_iter().chain(carets.iter().copied()) {
            if self.nodes.contains(id) {
                self.mark(id, DirtyMask::RENDER);
            }
        }
    }

    pub(crate) fn caret_hidden(&self, id: StableNodeId) -> bool {
        self.text.hidden_carets.contains(&id)
    }

    pub(crate) fn mark_layout(&mut self, id: StableNodeId) {
        if self.nodes.contains(id) {
            self.record_layout_invalidation(
                id,
                LayoutInvalidation::new(
                    LayoutInvalidationSource::Runtime,
                    InvalidationReason::UNKNOWN,
                    InvalidationKind::ALL,
                    LayoutStyleChange::ALL,
                    LayoutDependencyFootprint::ALL,
                ),
            );
        }
    }

    /// Whether the node is `Mounted`. Parked is not; Detach stays mounted but
    /// is omitted from the live document until inserted.
    pub fn is_mounted(&self, id: StableNodeId) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|node| node.mount == MountState::Mounted)
    }

    pub fn mount_state(&self, id: StableNodeId) -> Option<MountState> {
        self.nodes.get(id).map(|node| node.mount)
    }

    pub fn is_retired(&self, id: StableNodeId) -> bool {
        self.tree.retired.contains(id)
    }

    /// Total IDs retired over this world's lifetime.
    pub fn retired_ids(&self) -> usize {
        self.tree.retired.len()
    }

    /// Coalesced runs backing the retired ledger. Sequential allocation keeps
    /// this near-constant while [`Self::retired_ids`] grows with churn.
    pub fn retired_id_runs(&self) -> usize {
        self.tree.retired.runs()
    }

    pub fn generation(&self) -> u64 {
        self.invalidation.generation
    }

    /// What the framework's own controls say: the title bar's buttons, a
    /// dialog's confirm and cancel, the built-in settings page. Controls
    /// read it when they are projected or assembled.
    pub fn framework_strings(&self) -> &nana_ui_core::FrameworkStrings {
        &self.invalidation.framework_strings
    }

    pub(crate) fn set_framework_strings(&mut self, strings: Arc<nana_ui_core::FrameworkStrings>) {
        self.invalidation.framework_strings = strings;
    }

    /// Whether the active host advertises native screen color sampling.
    pub const fn eyedropper_supported(&self) -> bool {
        self.motion.eyedropper_supported
    }

    /// Records host screen color sampling capability, returning `true` when it changed.
    pub fn set_eyedropper_supported(&mut self, supported: bool) -> bool {
        if self.motion.eyedropper_supported == supported {
            return false;
        }
        self.motion.eyedropper_supported = supported;
        true
    }

    pub(crate) fn layout_source_epoch(&self) -> u64 {
        self.invalidation.layout_source_epoch
    }

    pub(crate) fn note_layout_source_change(&mut self) {
        self.invalidation.layout_source_epoch =
            self.invalidation.layout_source_epoch.wrapping_add(1);
    }

    /// Layout-length animations change used sizes without a style write,
    /// and an open triggered menu places its items where its trigger shows
    /// through scroll offsets and transforms (z-index nodes count those
    /// menus). A viewport snapshot must not answer those frames.
    pub(crate) fn layout_source_reusable(&self) -> bool {
        !self.has_layout_length_overlays() && self.invalidation.z_index_nodes == 0
    }

    /// Whether `id` is a document root node.
    pub(crate) fn is_document_node(&self, id: StableNodeId) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|record| matches!(record.kind.as_ref(), NodeKind::Document))
    }

    pub fn node(&self, id: StableNodeId) -> Option<NodeSnapshot> {
        let node = self.nodes.get(id)?;
        Some(NodeSnapshot {
            id,
            document: node.document,
            kind: node.kind.as_ref().clone(),
            parent: node.hierarchy.parent,
            children: node.hierarchy.children.as_ref().clone(),
        })
    }

    pub fn text(&self, id: StableNodeId) -> Option<&str> {
        self.nodes
            .contains(id)
            .then(|| self.nodes.text_content(id).value.as_str())
    }

    /// The text `id` is extracted with ([`ExtractedNode::text`]): a text
    /// node's always, an element's only when it has any.
    pub(crate) fn extracted_text(&self, id: StableNodeId) -> Option<&str> {
        let node = self.nodes.get(id)?;
        (matches!(node.kind.as_ref(), NodeKind::Text) || node.has_text)
            .then(|| self.nodes.text_content(id).value.as_str())
    }

    pub fn document_text_selection(
        &self,
        document: DocumentId,
    ) -> Option<&crate::DocumentTextSelection> {
        self.text.document_text_selections.get(&document)
    }

    pub fn set_document_text_selection(
        &mut self,
        document: DocumentId,
        selection: Option<crate::DocumentTextSelection>,
    ) {
        if self.text.document_text_selections.get(&document) == selection.as_ref() {
            return;
        }
        if let Some(previous) = self.text.document_text_selections.remove(&document)
            && self.contains(previous.node)
        {
            let _ = self.mark(previous.node, DirtyMask::RENDER);
        }
        if let Some(selection) = selection {
            if self.contains(selection.node) {
                let _ = self.mark(selection.node, DirtyMask::RENDER);
            }
            self.text
                .document_text_selections
                .insert(document, selection);
        }
    }

    pub(crate) fn drop_invalid_document_text_selections(&mut self) {
        let stale: Vec<DocumentId> = self
            .text
            .document_text_selections
            .iter()
            .filter_map(|(&document, selection)| {
                let keep = self.contains(selection.node)
                    && self
                        .computed_style(selection.node)
                        .is_some_and(|style| style.user_select.allows_document_select());
                (!keep).then_some(document)
            })
            .collect();
        for document in stale {
            self.set_document_text_selection(document, None);
        }
    }

    /// The style `id` was authored with. What the pipeline reads is its
    /// effective style, with a responsive variant written over it while its
    /// rule's bucket has one (Issue #265).
    pub fn node_style(&self, id: StableNodeId) -> Option<&NodeStyle> {
        let node = self.nodes.get(id)?;
        Some(
            self.overlays_a11y
                .responsive
                .authored(id)
                .unwrap_or(&node.style),
        )
    }

    /// [`Self::node_style`] of a live node.
    pub(super) fn authored_style(&self, id: StableNodeId) -> &NodeStyle {
        self.overlays_a11y
            .responsive
            .authored(id)
            .unwrap_or(&self.record(id).style)
    }

    /// `id`'s resolved style. A palette-only theme switch re-resolves no
    /// style, so its paint colours can be the previous palette's until the
    /// node restyles; widget paint derivation and extraction read them
    /// in the installed palette.
    pub fn computed_style(&self, id: StableNodeId) -> Option<&ComputedStyle> {
        self.nodes.get(id).map(|node| node.resolved.0.as_ref())
    }

    /// Whether the text backend changed since the last call, and clears it.
    pub(crate) fn take_text_backend_changed(&mut self) -> bool {
        std::mem::take(&mut self.text.text_backend_changed)
    }

    /// Measures chrome text painted on `id` through the engine that shaped
    /// this world, or by estimate before any engine has.
    pub(crate) fn chrome_text_measure(
        &self,
        id: StableNodeId,
    ) -> crate::text_width::ChromeTextMeasure<'_> {
        crate::text_width::ChromeTextMeasure::new(
            self.paint_text_engine.as_ref(),
            self.computed_style(id),
        )
    }

    /// Whether a mounted node is visible through every retained overlay branch.
    /// Dirty computed styles are derived from the local hierarchy instead of
    /// treating the previous frame's visibility as current authority.
    pub fn is_overlay_reachable(&self, id: StableNodeId) -> bool {
        let mut visibility = None;
        let mut child = id;
        let mut current = Some(id);
        while let Some(candidate) = current {
            // Visibility inherits from the nearest declaration; a visible child
            // may override a hidden parent. Read authored styles while dirty.
            visibility = visibility.or_else(|| {
                self.node_style(candidate)
                    .and_then(|style| style.layout.paint.visibility)
            });
            if !self.presence_live(candidate)
                || !self.menu_branch_open(candidate)
                || self
                    .node_style(candidate)
                    .is_some_and(|style| style.layout.omits_box())
            {
                return false;
            }
            let parent = self.parent_id(candidate);
            if let Some(parent) = parent {
                if self
                    .overlay_host(parent)
                    .is_some_and(|state| state.active != Some(child))
                    && !self.is_tooltip_anchor(child)
                {
                    return false;
                }
                child = parent;
            }
            current = parent;
        }
        visibility != Some(nana_ui_core::VisibilitySpec::Hidden)
    }

    pub fn interaction(&self, id: StableNodeId) -> Option<InteractionState> {
        self.nodes.get(id).map(|node| node.interaction)
    }

    /// The editor's committed text and selections, read from its session
    /// without a copy.
    pub fn text_input(&self, id: StableNodeId) -> Option<crate::TextInputView<'_>> {
        self.nodes.text_input(id)
    }

    pub fn text_input_presentation(&self, id: StableNodeId) -> Option<&TextInputPresentation> {
        self.nodes.text_input_presentation(id)
    }

    pub fn highlight_request(&self, id: StableNodeId) -> Option<&HighlightRequest> {
        self.nodes.highlight(id)
    }

    pub fn text_presentation(&self, id: StableNodeId) -> Option<&TextPresentation> {
        self.nodes.text_presentation(id)
    }

    pub fn has_presenter(&self, name: &str) -> bool {
        self.text.presenters.contains_key(name)
    }

    fn invalidate_presenter(&mut self, name: &str) {
        let ids = self.nodes.keys().collect::<Vec<_>>();
        for id in ids {
            if self
                .nodes
                .highlight(id)
                .is_some_and(|request| request.presenter.as_ref() == name)
            {
                self.nodes.set_text_presentation(id, None);
                self.mark(id, DirtyMask::TEXT | DirtyMask::RENDER);
            }
            if self
                .widget_visual_ref(id)
                .is_some_and(|visual| visual.on_presenter_invalidated(name))
            {
                self.mark(id, DirtyMask::RENDER);
            }
        }
        for cache in self.invalidation.caches.borrow_mut().values_mut() {
            cache.clear();
        }
    }

    /// Install a named text presenter. Matching [`HighlightRequest`] nodes are
    /// marked dirty so the next TEXT system can derive spans.
    pub fn register_presenter(
        &mut self,
        presenter: Box<dyn TextPresenter>,
    ) -> Result<(), UiWorldError> {
        let name = presenter.name().trim();
        if name.is_empty() {
            return Err(UiWorldError::InvalidPresenter);
        }
        if self.text.presenters.contains_key(name) {
            return Err(UiWorldError::DuplicatePresenter(name.to_owned()));
        }
        let name = name.to_owned();
        self.text.presenters.insert(name.clone(), presenter);
        self.invalidate_presenter(&name);
        Ok(())
    }

    /// Install `presenter`, replacing any existing presenter registered under
    /// the same name and invalidating cached highlights on matching nodes.
    pub fn replace_presenter(
        &mut self,
        presenter: Box<dyn TextPresenter>,
    ) -> Result<Option<Box<dyn TextPresenter>>, UiWorldError> {
        let name = presenter.name().trim();
        if name.is_empty() {
            return Err(UiWorldError::InvalidPresenter);
        }
        let name = name.to_owned();
        let previous = self.text.presenters.insert(name.clone(), presenter);
        self.invalidate_presenter(&name);
        Ok(previous)
    }

    /// Spans the presenter `presenter` gives `source` as `language`, or
    /// `None` when no such presenter is registered or it colors nothing.
    /// Fenced code in [`crate::NativeMarkdown`] paints through this.
    pub fn code_presentation(
        &self,
        presenter: &str,
        language: &str,
        source: &str,
    ) -> Option<Arc<[crate::TextSpan]>> {
        struct CodePresentationEntry {
            hash: u64,
            presenter: Arc<str>,
            language: Arc<str>,
            source: Arc<str>,
            spans: Arc<[crate::TextSpan]>,
        }
        let presenter_impl = self.text.presenters.get(presenter)?;
        let key = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            (presenter, language, source).hash(&mut hasher);
            hasher.finish()
        };
        if let Some(hit) = self.with_world_vec_cache::<CodePresentationEntry, _>(|held| {
            held.iter()
                .find(|entry| {
                    entry.hash == key
                        && entry.presenter.as_ref() == presenter
                        && entry.language.as_ref() == language
                        && entry.source.as_ref() == source
                })
                .map(|entry| Arc::clone(&entry.spans))
        }) {
            return (!hit.is_empty()).then_some(hit);
        }
        let request = HighlightRequest::new(presenter, language);
        let spans: Arc<[crate::TextSpan]> =
            crate::presentation::sanitize_spans(source, presenter_impl.present(source, &request))
                .into();
        self.with_world_vec_cache::<CodePresentationEntry, _>(|held| {
            if held.len() >= 128 {
                held.remove(0);
            }
            held.push(CodePresentationEntry {
                hash: key,
                presenter: Arc::from(presenter),
                language: Arc::from(language),
                source: Arc::from(source),
                spans: Arc::clone(&spans),
            });
        });
        (!spans.is_empty()).then_some(spans)
    }

    /// Derive [`TextPresentation`] for scheduled text nodes. Committed text
    /// only; IME preedit is ignored here and omitted from extraction.
    pub fn resolve_presentations(&mut self, ids: &[StableNodeId]) -> Result<(), UiWorldError> {
        for &id in ids {
            if !self.contains(id) {
                return Err(UiWorldError::MissingNode(id));
            }
            let Some(request) = self.nodes.highlight(id).cloned() else {
                if self.nodes.text_presentation(id).is_some() {
                    self.nodes.set_text_presentation(id, None);
                }
                continue;
            };
            let text = self.committed_presentation_text(id);
            let source = crate::presentation::presentation_source(&text, &request);
            if self
                .nodes
                .text_presentation(id)
                .is_some_and(|presentation| presentation.source == source)
            {
                continue;
            }
            // 基础层先出，语义 overlay 在 presenter 结果之后、sanitize 之前
            // 合并（overlay 段优先，重叠处丢基础层）；presenter 未注册时
            // 基础层为空，overlay 仍单独生效（宿主喂数据、框架只渲染）。
            let base = self
                .text
                .presenters
                .get(request.presenter.as_ref())
                .map(|presenter| presenter.present(&text, &request))
                .unwrap_or_default();
            let spans = match request.overlay.as_ref() {
                Some(overlay) => crate::presentation::sanitize_spans(
                    &text,
                    crate::presentation::merge_overlay_spans(base, overlay),
                ),
                None => crate::presentation::sanitize_spans(&text, base),
            };
            self.nodes
                .set_text_presentation(id, Some(TextPresentation { spans, source }));
        }
        Ok(())
    }

    fn committed_presentation_text(&self, id: StableNodeId) -> crate::TextValue {
        self.nodes
            .text_input(id)
            .map(|state| state.value_shared())
            .unwrap_or_else(|| self.nodes.text_content(id).value.clone())
    }

    /// The per-glyph presentation of a rich text node.
    pub fn glyph_presentation(&self, id: StableNodeId) -> Option<&nana_ui_core::GlyphPresentation> {
        self.nodes.glyph_presentation(id)
    }

    /// The caret and selection marks of a rich text editor node.
    pub fn rich_editor_marks(&self, id: StableNodeId) -> Option<&crate::RichEditorMarks> {
        self.nodes.rich_editor_marks(id)
    }

    /// The rich text `id` was given with `SetRichText`, if any.
    pub fn rich_text(&self, id: StableNodeId) -> Option<&nana_ui_core::RichText> {
        self.nodes.rich_text(id)
    }

    pub fn text_metrics(&self, id: StableNodeId) -> Option<TextMetrics> {
        self.nodes.contains(id).then(|| self.nodes.text_metrics(id))
    }

    /// The width a plain text that wrapped to its box takes unwrapped, when
    /// that is wider than the lines it wrapped to: what it asks of layout
    /// once its box may grow. For a select that sizes to its options
    /// ([`crate::Select::fit_options`]) it is also its widest option, when
    /// that is wider than the label it shows. `None` otherwise.
    pub(crate) fn text_natural_width(&self, id: StableNodeId) -> Option<f32> {
        self.nodes.text_natural_width(id).copied()
    }

    /// The width a plain text that wraps was last shaped against: its box
    /// then, or infinity before it had one. Negative infinity when its
    /// widest line cannot break: that line is as wide in a box of any width,
    /// however narrow. `None` for text that does not wrap.
    pub(crate) fn text_wrap_limit(&self, id: StableNodeId) -> Option<f32> {
        self.nodes.text_wrap_limit(id).copied()
    }

    /// The editor's IME state: its preedit, or an empty one while an IME is
    /// attached with nothing composed.
    pub fn ime(&self, id: StableNodeId) -> Option<crate::ImeView<'_>> {
        self.nodes.ime(id)
    }

    pub fn custom_render(&self, id: StableNodeId) -> Option<&SceneGpuNode> {
        self.nodes.custom_render(id)
    }

    pub fn has_event(&self, id: StableNodeId, event: &str) -> bool {
        self.event_listeners(id)
            .is_some_and(|listeners| listeners.contains(event))
    }

    pub fn event_listeners(&self, id: StableNodeId) -> Option<&EventListeners> {
        self.nodes.event_listeners(id)
    }

    pub fn component_type(&self, id: StableNodeId) -> Option<&ComponentTypeId> {
        self.nodes.component_type(id)
    }

    /// Live nodes of one component type in `document`, in no particular order.
    ///
    /// Callers that used to walk `document_order` and filter cost the number of
    /// that component instead of the world size.
    pub fn nodes_of_component(
        &self,
        document: DocumentId,
        component: &str,
    ) -> impl Iterator<Item = StableNodeId> + '_ {
        self.tree
            .nodes_by_component
            .get(component)
            .into_iter()
            .flatten()
            .copied()
            .filter(move |id| self.document_of(*id) == Some(document))
    }

    /// Keep [`Self::nodes_by_component`] in step with a node's component type.
    fn reindex_component(&mut self, id: StableNodeId, next: Option<&ComponentTypeId>) {
        if let Some(previous) = self.nodes.component_type(id).cloned()
            && let Some(nodes) = self.tree.nodes_by_component.get_mut(&previous)
        {
            nodes.remove(&id);
            if nodes.is_empty() {
                self.tree.nodes_by_component.remove(&previous);
            }
        }
        if let Some(next) = next {
            self.tree
                .nodes_by_component
                .entry(next.clone())
                .or_default()
                .insert(id);
        }
    }

    fn note_structural_change(&mut self, parent: StableNodeId) {
        if self.tree.structural_change_parents.last() != Some(&parent) {
            self.tree.structural_change_parents.push(parent);
        }
        // Whether it has inline-level children, and so a strut, may have
        // changed with them.
        self.text.strut_candidates.push(parent);
    }

    /// Parents whose child list changed since the last drain, or one of
    /// whose children started or stopped generating a box (`hidden`,
    /// `display: none`), deduplicated in ascending order. Consumers must
    /// drain per commit so scheduled reprojections observe the post-mutation
    /// tree.
    pub fn take_structural_change_parents(&mut self) -> Vec<StableNodeId> {
        let mut parents = std::mem::take(&mut self.tree.structural_change_parents);
        parents.sort_unstable();
        parents.dedup();
        parents
    }

    pub fn event_targets(&self, document: DocumentId) -> HashSet<(u64, String)> {
        self.document_order(document)
            .into_iter()
            .flat_map(|id| {
                self.event_listeners(id)
                    .into_iter()
                    .flat_map(move |listeners| {
                        listeners
                            .iter()
                            .map(move |event| (id.get(), event.to_string()))
                    })
            })
            .collect()
    }

    /// Returns the open widget visual attached to `id` without cloning the handle.
    pub(crate) fn widget_visual_ref(&self, id: StableNodeId) -> Option<&crate::WidgetVisualHandle> {
        self.nodes.widget_visual(id)
    }

    /// Whether any node carries a widget visual handle, so a pass that asks
    /// per node can skip the map lookup when none exists.
    pub(crate) fn has_widget_visuals(&self) -> bool {
        self.nodes.has_widget_visuals()
    }

    /// Returns the open widget visual attached to `id`, if any.
    pub fn widget_visual(&self, id: StableNodeId) -> Option<crate::WidgetVisualHandle> {
        self.nodes.widget_visual(id).cloned()
    }

    /// Returns a typed reference to `id`'s open widget visual when it matches `V`.
    pub fn widget_visual_as<V: crate::WidgetVisual>(&self, id: StableNodeId) -> Option<&V> {
        self.nodes.widget_visual(id)?.downcast_ref::<V>()
    }

    pub(crate) fn geometry_frame_id(&self) -> Option<StableNodeId> {
        self.invalidation.geometry_frame.get()
    }

    pub(crate) fn with_geometry_frame<R>(
        &self,
        frame: Option<StableNodeId>,
        mark_page_on_nested: bool,
        f: impl FnOnce() -> R,
    ) -> R {
        let previous = self.invalidation.geometry_frame.replace(frame);
        if mark_page_on_nested && previous.is_some() {
            self.invalidation.geometry_read_page.set(true);
        }
        let result = f();
        self.invalidation.geometry_frame.set(previous);
        result
    }

    pub(crate) fn query_visual_geometry<V: crate::WidgetVisual, R>(
        &self,
        id: StableNodeId,
        require_painted_style: bool,
        frame: Option<StableNodeId>,
        mark_page_on_nested: bool,
        f: impl FnOnce(&V, Option<&Arc<ComputedStyle>>) -> Option<R>,
    ) -> Option<R> {
        let visual = self.widget_visual_as::<V>(id)?;
        let style = if require_painted_style {
            Some(self.painted_style(id)?)
        } else {
            None
        };
        self.with_geometry_frame(frame, mark_page_on_nested, || f(visual, style.as_ref()))
    }

    pub(crate) fn resolved_layout_of(&self, id: StableNodeId) -> &Arc<nana_ui_core::LayoutStyle> {
        &self.record(id).resolved_layout
    }

    /// Cross-axis width a vertical scroll container clears inside its
    /// content box when its content overflows vertically (`0.0` unless the
    /// node opted into [`ScrollView::clear_scrollbar_lane`] and has a visible
    /// vertical scrollbar without an outer [`ScrollbarSkin::room`] gutter).
    pub(crate) fn vertical_scrollbar_reserve(
        &self,
        id: StableNodeId,
        style: &nana_ui_core::LayoutStyle,
    ) -> f32 {
        if !style.overflow_y.scrolls() || style.paint.scrollbar.and_then(|s| s.room).is_some() {
            return 0.0;
        }
        let Some(visual) = self.widget_visual_as::<crate::ScrollbarVisual>(id) else {
            return 0.0;
        };
        if !visual.clear_scrollbar_lane
            || matches!(visual.visibility, nana_ui_core::ScrollbarVisibility::Hidden)
        {
            return 0.0;
        }
        let base = self.node_style_model(id).metrics.scrollbar;
        let chrome = style
            .paint
            .scrollbar
            .map(|skin| skin.metrics(base))
            .unwrap_or(base);
        chrome.reserved_gutter()
    }

    /// Projects `id`'s open widget visual in page coordinates, matching extraction.
    pub fn widget_paint(&self, id: StableNodeId) -> Option<Arc<crate::WidgetPaintOutput>> {
        let visual = self.nodes.widget_visual(id)?;
        let style = self.painted_style(id)?;
        self.page_widget_paint(id, visual, &style)
    }

    /// The node's `min-height` / `max-height` in px, resolved the way layout
    /// resolves them: percentages against the parent's content box (the
    /// viewport for a root), `vh` against the document viewport and `em`
    /// against the nearest declared font size. The values are in the box
    /// the node's `box-sizing` names.
    pub(crate) fn resolved_height_limits(&self, id: StableNodeId) -> Option<(f32, Option<f32>)> {
        let style = self.layout_style(id)?;
        let viewport = self.document_viewport_of(id);
        let percent_base = match self.parent_id(id) {
            Some(parent) => self
                .component_content_box(parent)
                .map(|bounds| bounds.height),
            None => viewport.map(|viewport| viewport.height),
        };
        let mut element_px = style.font_size;
        let mut ancestor = self.parent_id(id);
        while element_px.is_none()
            && let Some(node) = ancestor
        {
            element_px = self.layout_style(node).and_then(|style| style.font_size);
            ancestor = self.parent_id(node);
        }
        let fonts = nana_ui_core::FontSizeContext::new(
            nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX,
            element_px.unwrap_or(nana_ui_core::FontSizeContext::DEFAULT_ROOT_PX),
        );
        let vp = viewport.map(|viewport| (viewport.width, viewport.height));
        Some((
            style.resolved_min_height_fonts(percent_base, vp, fonts),
            style.resolved_max_height_fonts(percent_base, vp, fonts),
        ))
    }

    pub(crate) fn component_content_box(&self, id: StableNodeId) -> Option<LayoutBox> {
        if let Some(meta) = self.published_layout_meta(id) {
            return Some(crate::layout_result::place_box(
                self.layout_origin(id)?,
                meta.content_box,
            ));
        }
        let (_, content) = self.own_boxes(id)?;
        Some(crate::layout_result::place_box(
            self.layout_origin(id)?,
            content,
        ))
    }

    /// The box layout last wrote for `id` and the content box in it, both
    /// from the box's own origin.
    fn own_boxes(&self, id: StableNodeId) -> Option<(LayoutBox, LayoutBox)> {
        let node = self.nodes.get(id)?;
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            ..self.nodes.local_layout(id)
        };
        let border = node.resolved_layout.resolved_border_edges();
        let own = crate::LayoutResult::from_box(bounds, self.used_layout_padding(id), border);
        Some((bounds, own.content_box))
    }

    pub fn accessibility(
        &self,
        id: StableNodeId,
    ) -> Option<std::borrow::Cow<'_, AccessibilityState>> {
        self.nodes
            .contains(id)
            .then(|| self.nodes.accessibility(id))
    }

    pub(crate) fn accessibility_eq(&self, id: StableNodeId, expected: &AccessibilityState) -> bool {
        self.nodes.accessibility_eq(id, expected)
    }

    pub(crate) fn accessible_label_arc(&self, id: StableNodeId) -> Option<Arc<str>> {
        self.nodes.accessible_label_arc(id)
    }

    /// The node whose text names `id` when it has no label of its own; see
    /// [`MutationQueue::set_labelled_by`].
    pub fn labelled_by(&self, id: StableNodeId) -> Option<StableNodeId> {
        self.overlays_a11y.labelled_by.get(&id).copied()
    }

    /// Relate `id` to the node that names it, or drop the relation.
    fn set_labelled_by(&mut self, id: StableNodeId, label: Option<StableNodeId>) {
        if let Some(previous) = self.overlays_a11y.labelled_by.remove(&id)
            && let Some(controls) = self.overlays_a11y.labels.get_mut(&previous)
        {
            controls.remove(&id);
            if controls.is_empty() {
                self.overlays_a11y.labels.remove(&previous);
            }
        }
        if let Some(label) = label {
            self.overlays_a11y.labelled_by.insert(id, label);
            self.overlays_a11y
                .labels
                .entry(label)
                .or_default()
                .insert(id);
        }
    }

    /// Drop every naming relation `id` is an end of: it is gone.
    fn forget_labelled_by(&mut self, id: StableNodeId) {
        self.set_labelled_by(id, None);
        if let Some(controls) = self.overlays_a11y.labels.remove(&id) {
            for control in controls {
                self.overlays_a11y.labelled_by.remove(&control);
                if self.nodes.contains(control) {
                    self.mark(control, DirtyMask::ACCESSIBILITY);
                }
            }
        }
    }

    /// How changes inside `id` are announced, when a composite made it a
    /// live region; see [`MutationQueue::set_live`].
    pub fn live(&self, id: StableNodeId) -> Option<AccessibilityLive> {
        self.overlays_a11y.live_regions.get(&id).copied()
    }

    /// Make `id` a live region, or stop it being one.
    fn set_live(&mut self, id: StableNodeId, live: Option<AccessibilityLive>) {
        match live {
            Some(live) => {
                self.overlays_a11y.live_regions.insert(id, live);
            }
            None => {
                self.overlays_a11y.live_regions.remove(&id);
            }
        }
    }

    /// Explicit `aria-selected` override on `id`, if any (`El::aria_selected`).
    pub fn selected_override(&self, id: StableNodeId) -> Option<bool> {
        self.overlays_a11y.selected.get(&id).copied()
    }

    /// Effective `aria-selected` state of `id`, reading the explicit override
    /// first and falling back to its component's [`AccessibilityState::selected`].
    pub fn effective_selected(&self, id: StableNodeId) -> Option<bool> {
        self.overlays_a11y
            .selected
            .get(&id)
            .copied()
            .or_else(|| self.nodes.accessibility(id).selected)
    }

    /// Why `id`, or a control inside it, cannot be used, when `id` itself
    /// says so (`El::disabled_reason`).
    pub fn disabled_reason(&self, id: StableNodeId) -> Option<&Arc<str>> {
        self.overlays_a11y.disabled_reasons.get(&id)
    }

    /// The reason that counts for `id`: its own or the nearest above it.
    pub fn effective_disabled_reason(&self, id: StableNodeId) -> Option<&Arc<str>> {
        if self.overlays_a11y.disabled_reasons.is_empty() {
            return None;
        }
        let mut current = Some(id);
        while let Some(node) = current {
            if let Some(reason) = self.disabled_reason(node) {
                return Some(reason);
            }
            current = self.parent_id(node);
        }
        None
    }

    /// Returns whether it changed.
    fn set_disabled_reason(&mut self, id: StableNodeId, reason: Option<Arc<str>>) -> bool {
        let reasons = &mut self.overlays_a11y.disabled_reasons;
        match reason.filter(|reason| !reason.trim().is_empty()) {
            Some(reason) => {
                reasons.get(&id) != Some(&reason) && {
                    reasons.insert(id, reason);
                    true
                }
            }
            None => reasons.remove(&id).is_some(),
        }
    }

    fn set_selected_override(&mut self, id: StableNodeId, selected: Option<bool>) {
        match selected {
            Some(selected) => {
                self.overlays_a11y.selected.insert(id, selected);
            }
            None => {
                self.overlays_a11y.selected.remove(&id);
            }
        }
    }

    /// Explicit native hit-test behavior override on `id`, if set via
    /// [`MutationQueue::set_hit_test_behavior`].
    pub fn hit_test_behavior_override(
        &self,
        id: StableNodeId,
    ) -> Option<nana_ui_core::HitTestBehavior> {
        if self.hit_index.hit_behaviors.is_empty() {
            return None;
        }
        self.hit_index.hit_behaviors.get(&id).copied()
    }

    /// Effective native hit-test behavior of `id`, checking the explicit mutation
    /// override before falling back to [`nana_ui_core::LayoutStyle::hit_test`].
    pub fn hit_test_behavior(&self, id: StableNodeId) -> nana_ui_core::HitTestBehavior {
        self.hit_test_behavior_override(id)
            .or_else(|| self.nodes.get(id).and_then(|r| r.resolved_layout.hit_test))
            .unwrap_or(nana_ui_core::HitTestBehavior::Auto)
    }

    fn set_hit_test_behavior_override(
        &mut self,
        id: StableNodeId,
        behavior: Option<nana_ui_core::HitTestBehavior>,
    ) -> bool {
        let changed = match behavior {
            Some(behavior) => self
                .hit_index
                .hit_behaviors
                .insert(id, behavior)
                .is_none_or(|prev| prev != behavior),
            None => self.hit_index.hit_behaviors.remove(&id).is_some(),
        };
        if changed {
            self.hit_index.region_epoch = self.hit_index.region_epoch.wrapping_add(1);
        }
        changed
    }

    /// Epoch bumped whenever hit-test geometry, clips, visibility, or native
    /// hit-test intent changes. Unchanged across idle frames and pointer moves.
    pub fn input_region_epoch(&self) -> u64 {
        self.hit_index.region_epoch
    }

    /// Visual mounting scope of `id`, if one was assigned via
    /// [`MutationQueue::set_overlay_mount`].
    pub fn overlay_mount(&self, id: StableNodeId) -> Option<nana_ui_core::OverlayMount> {
        if !self.nodes.has_overlay_mounts() {
            return None;
        }
        self.nodes.overlay_mount(id).copied()
    }

    pub fn overlay_host(&self, id: StableNodeId) -> Option<OverlayHostState> {
        self.nodes.overlay_host(id).copied()
    }

    /// Nodes that carry an `OverlayHostState`. Overlay validation iterates this
    /// instead of the entity index so cost tracks host count, not world size.
    pub(crate) fn overlay_host_ids(
        &self,
        document: DocumentId,
    ) -> impl Iterator<Item = StableNodeId> + '_ {
        self.overlays_a11y
            .overlay_hosts_by_document
            .get(&document)
            .into_iter()
            .flatten()
            .copied()
    }

    /// Drop focus and composition when dirty visual or interaction state makes
    /// the focused node ineligible.
    pub fn reconcile_focus(&mut self, ids: &[StableNodeId]) {
        // A settled document has no focused node. Building a membership set
        // of every style-dirty id just to discover that is the whole cost.
        if self.input.focused.is_empty() {
            return;
        }
        let dirty = ids.iter().copied().collect::<HashSet<_>>();
        let invalid_focus = self
            .input
            .focused
            .iter()
            .filter_map(|(&document, &id)| {
                let invalid = dirty.contains(&id)
                    && (!self.record(id).resolved.0.visible
                        || self.record(id).resolved.0.inert
                        || !self.record(id).interaction.focusable);
                invalid.then_some((document, id))
            })
            .collect::<Vec<_>>();
        for (document, id) in invalid_focus {
            self.input.focused.remove(&document);
            self.remove_ime(id);
            self.mark_focus_changed(id);
        }
    }

    fn record(&self, id: StableNodeId) -> &NodeRecord {
        self.nodes
            .get(id)
            .expect("entity must have runtime component")
    }

    fn record_mut(&mut self, id: StableNodeId) -> &mut NodeRecord {
        self.nodes
            .get_mut(id)
            .expect("entity must have runtime component")
    }

    /// Records a change to a node's authored text.
    fn invalidate_text_content(&mut self, id: StableNodeId) {
        self.nodes
            .invalidate_text(id, crate::text_node::TextDirty::CONTENT);
        if !self.record(id).has_text {
            // Emptied text has nothing to draw, and a non-Text element without
            // text never reaches a text pass that could release it later.
            self.nodes.release_text_layout(id);
        }
    }

    /// Gives `id` rich text, or drops its spans (`None`), pricing the change
    /// by the tier it touches ([`crate::text_node::classify_rich_change`]).
    pub(super) fn apply_rich_text(
        &mut self,
        id: StableNodeId,
        rich: Option<&nana_ui_core::RichText>,
    ) {
        use crate::text_node::TextDirty;
        let previous = self.nodes.rich_text(id).cloned();
        let text_changed =
            rich.is_some_and(|rich| self.nodes.text_content(id).value.as_str() != rich.text());
        if text_changed && self.nodes.rich_editor_marks(id).is_some() {
            self.nodes.set_text_viewport_pin(id, None);
        }
        let mut dirty = if text_changed {
            // New text: whatever spans it has are styled afresh, and the
            // scene's paint runs follow them.
            let mut dirty = TextDirty::PAINT;
            if rich.is_some_and(|rich| !rich.objects().is_empty()) {
                dirty |= TextDirty::CONSTRAINT;
            }
            if rich.is_some_and(|rich| {
                rich.spans()
                    .iter()
                    .any(|(_, style)| !style.shape.is_empty())
            }) {
                dirty |= TextDirty::SHAPE_STYLE;
            }
            dirty
        } else {
            crate::text_node::classify_rich_change(previous.as_ref(), rich)
        };
        // The content class was settled above; what is left are the tiers.
        dirty = dirty.intersection(
            TextDirty::SHAPE_STYLE
                .union(TextDirty::CONSTRAINT)
                .union(TextDirty::PAINT)
                .union(TextDirty::GLYPH_PRESENTATION),
        );
        let canonical = rich.cloned().map(crate::InlineContent::from);
        self.nodes.set_rich_text(
            id,
            canonical
                .as_ref()
                .and_then(crate::InlineContent::rich_text)
                .cloned(),
        );
        let mut marks = 0u16;
        if text_changed {
            self.mark_inline_text_owners(id);
            let rich = rich.expect("text only changes when a value was given");
            self.nodes.set_text_content(
                id,
                crate::TextContent::new(std::sync::Arc::clone(rich.shared_text())),
            );
            self.invalidate_text_content(id);
            marks |= DirtyMask::TEXT | DirtyMask::RENDER | DirtyMask::ACCESSIBILITY;
        }
        self.nodes.invalidate_text(id, dirty);
        if dirty.intersects(TextDirty::SHAPE_STYLE.union(TextDirty::CONSTRAINT)) {
            marks |= DirtyMask::TEXT | DirtyMask::RENDER;
        }
        if dirty.contains(TextDirty::PAINT) {
            marks |= DirtyMask::RENDER;
        }
        // An effect index alone is read by the presentation layer only: the
        // scene carries the new per-glyph table and no text pass runs.
        if dirty.contains(TextDirty::GLYPH_PRESENTATION) {
            marks |= DirtyMask::RENDER;
        }
        if marks != 0 {
            self.mark(id, marks);
        }
        self.recompute_node_theme_deps(id);
    }

    /// The writing mode and direction `id` lays out in. See
    /// [`record_writing`].
    pub(crate) fn layout_writing(&self, id: StableNodeId) -> nana_ui_core::WritingContext {
        self.nodes
            .get(id)
            .map_or_else(Default::default, record_writing)
    }

    /// The writing context of `id`'s containing block: its parent's (its own
    /// for a root). `id`'s percentage margins and paddings resolve against
    /// that block's inline size (CSS Box Model §5), so a node that sets a
    /// writing mode orthogonal to its parent's still resolves on the parent's
    /// inline axis.
    pub(crate) fn containing_writing(&self, id: StableNodeId) -> nana_ui_core::WritingContext {
        self.nodes
            .get(id)
            .map_or_else(Default::default, record_containing_writing)
    }

    /// The corner radius `id`'s resolved layout carries: its design intent
    /// resolved against the installed theme, or the number it wrote.
    pub(crate) fn resolved_border_radius(&self, id: StableNodeId) -> Option<f32> {
        if !self.contains(id) {
            return None;
        }
        self.record(id).resolved_layout.border_radius
    }

    /// Resolved border edges carried by `id`'s resolved layout.
    pub(crate) fn resolved_border_edges(&self, id: StableNodeId) -> nana_ui_core::PaddingSpec {
        self.nodes.get(id).map_or_else(Default::default, |record| {
            record.resolved_layout.resolved_border_edges()
        })
    }

    /// The node's parent, without copying the node as [`Self::node`] does.
    pub fn parent_id(&self, id: StableNodeId) -> Option<StableNodeId> {
        self.nodes.get(id)?.hierarchy.parent
    }

    /// The node's element tag, without copying the node as [`Self::node`]
    /// does; `None` for a node that is not an element or not in the world.
    pub(crate) fn element_tag(&self, id: StableNodeId) -> Option<&str> {
        match self.nodes.get(id)?.kind.as_ref() {
            NodeKind::Element { tag } => Some(tag),
            _ => None,
        }
    }

    /// The node's children, without copying the node as [`Self::node`] does;
    /// empty for a node that is not in the world.
    pub(crate) fn child_ids(&self, id: StableNodeId) -> &[StableNodeId] {
        self.nodes
            .get(id)
            .map_or(&[], |node| node.hierarchy.children.as_slice())
    }

    /// The document `id` belongs to; `None` for a node that does not exist.
    pub fn document_of(&self, id: StableNodeId) -> Option<DocumentId> {
        self.nodes.get(id).map(|node| node.document)
    }

    pub(crate) fn is_focus_visible_node(&self, id: StableNodeId) -> bool {
        self.document_of(id)
            .and_then(|document| self.focus_visible(document))
            == Some(id)
    }

    pub(crate) fn is_focused_node(&self, id: StableNodeId) -> bool {
        self.document_of(id)
            .and_then(|document| self.focused(document))
            == Some(id)
    }

    pub(crate) fn widget_interaction_state(&self, id: StableNodeId) -> (bool, bool, bool) {
        let hovered = self
            .input
            .pointer_hover
            .values()
            .any(|target| *target == id);
        let pressed = self
            .input
            .pointer_press
            .values()
            .any(|target| *target == id);
        let disabled = self.nodes.accessibility(id).disabled;
        (hovered, pressed, disabled)
    }

    fn note_z_index_presence(&mut self, was_present: bool, now_present: bool) {
        bump_presence(
            &mut self.invalidation.z_index_nodes,
            was_present,
            now_present,
        );
    }

    fn forget_visual_presence(&mut self, id: StableNodeId) {
        self.apply_presence_flags(Some(id), PresenceFlags::NONE);
    }

    pub fn is_descendant_or_self(&self, id: StableNodeId, ancestor: StableNodeId) -> bool {
        let mut current = Some(id);
        while let Some(candidate) = current {
            if candidate == ancestor {
                return true;
            }
            current = self.parent_id(candidate);
        }
        false
    }

    pub(crate) fn confirm_action_effect(&self, id: StableNodeId) -> Option<(bool, bool, bool)> {
        if !self.has_visual_role(crate::VisualRole::DESCENDANT_ACTION_EFFECT) {
            return None;
        }
        let mut current = self.parent_id(id);
        while let Some(ancestor) = current {
            if let Some(effect) = self
                .widget_visual_ref(ancestor)
                .and_then(|v| v.descendant_action_effect(self, id))
            {
                return Some(effect);
            }
            current = self.parent_id(ancestor);
        }
        None
    }

    pub(crate) fn has_active_scrollbar_chrome(&self, id: StableNodeId) -> bool {
        self.widget_visual_ref(id)
            .is_some_and(|v| v.is(crate::VisualRole::SHOWN_SCROLLBAR))
            && self.scrollbar_bars(id).is_some()
    }

    pub(crate) fn scrollbar_subtree_visible(&self, id: StableNodeId) -> bool {
        let mut current = Some(id);
        while let Some(node_id) = current {
            let Some(node) = self.nodes.get(node_id) else {
                return false;
            };
            if !node.resolved.0.box_visible
                || !node.resolved.0.visible
                || node.resolved.0.opacity <= 0.0
                || self.motion_blocks_input(node_id)
            {
                return false;
            }
            current = self.parent_id(node_id);
        }
        true
    }

    /// Whether `target` can be what a pointer of `document` is over: the
    /// hover and capture owner routing writes each sample.
    pub(crate) fn accepts_pointer(&self, document: DocumentId, target: StableNodeId) -> bool {
        self.validate_pointer_target(document, target).is_ok()
    }

    fn validate_pointer_target(
        &self,
        document: DocumentId,
        target: StableNodeId,
    ) -> Result<(), UiWorldError> {
        let node = self
            .nodes
            .get(target)
            .ok_or(UiWorldError::MissingNode(target))?;
        if node.document != document {
            return Err(UiWorldError::PointerDocument { document, target });
        }
        if !self.is_mounted(target) || !node.interaction.pointer_events || self.is_inert(target) {
            return Err(UiWorldError::NotPointerInteractive(target));
        }
        if !self.used_pointer_events(target).hittable()
            || !node.resolved.0.pointer_events.hittable()
        {
            if self.has_active_scrollbar_chrome(target) && self.scrollbar_subtree_visible(target) {
                return Ok(());
            }
            return Err(UiWorldError::NotPointerInteractive(target));
        }
        Ok(())
    }

    fn used_pointer_events(&self, id: StableNodeId) -> PointerEventsSpec {
        if self.record(id).depth > page_origins::DIRECT_DEPTH
            && let Ok(mut memo) = self.hit_index.pointer_events_memo.try_borrow_mut()
            && let Some(memo) = memo.as_mut()
        {
            return self.used_pointer_events_remembered(id, memo);
        }
        self.walked_pointer_events(id)
    }

    /// [`Self::used_pointer_events`], every ancestor walked.
    fn walked_pointer_events(&self, id: StableNodeId) -> PointerEventsSpec {
        let mut current = Some(id);
        while let Some(node) = current {
            #[cfg(test)]
            page_origins::steps::step(page_origins::steps::Walk::PointerEvents);
            if let Some(specified) = self.record(node).style.layout.pointer_events {
                return specified;
            }
            current = self.parent_id(node);
        }
        PointerEventsSpec::Auto
    }

    /// [`Self::used_pointer_events`] through `memo`: the nodes a walk
    /// passes take the answer it finds, so the nodes of a deep chain each
    /// walk a step.
    fn used_pointer_events_remembered(
        &self,
        id: StableNodeId,
        memo: &mut NodeMap<PointerEventsSpec>,
    ) -> PointerEventsSpec {
        let mut passed = Vec::new();
        let mut current = Some(id);
        let used = loop {
            let Some(node) = current else {
                break PointerEventsSpec::Auto;
            };
            #[cfg(test)]
            page_origins::steps::step(page_origins::steps::Walk::PointerEvents);
            if let Some(&known) = memo.get(&node) {
                break known;
            }
            if let Some(specified) = self.record(node).style.layout.pointer_events {
                break specified;
            }
            passed.push(node);
            current = self.parent_id(node);
        };
        for node in passed {
            memo.insert(node, used);
        }
        #[cfg(test)]
        let walked = page_origins::steps::uncounted(|| self.walked_pointer_events(id));
        #[cfg(all(not(test), feature = "layout-verify"))]
        let walked = self.walked_pointer_events(id);
        #[cfg(any(test, feature = "layout-verify"))]
        assert_eq!(used, walked, "{id:?}: remembered pointer events");
        used
    }

    fn parent_used_pointer_events(&self, id: StableNodeId) -> PointerEventsSpec {
        self.parent_id(id)
            .map(|parent| self.used_pointer_events(parent))
            .unwrap_or(PointerEventsSpec::Auto)
    }

    /// `child`'s index among `parent`'s children, without scanning them
    /// while the retained index is current.
    pub(crate) fn child_index(&self, parent: StableNodeId, child: StableNodeId) -> Option<usize> {
        let children = &self.nodes.get(parent)?.hierarchy.children;
        self.recorded_child_index(parent, child)
            .or_else(|| children.iter().position(|id| *id == child))
    }

    /// `child`'s index among `parent`'s children by the number it records,
    /// if that number is current.
    pub(crate) fn recorded_child_index(
        &self,
        parent: StableNodeId,
        child: StableNodeId,
    ) -> Option<usize> {
        let hierarchy = &self.nodes.get(parent)?.hierarchy;
        let number = self.nodes.get(child)?.hierarchy.index_in_parent;
        let index = number.wrapping_sub(hierarchy.children_base) as usize;
        (hierarchy.children.get(index) == Some(&child)).then_some(index)
    }

    pub(crate) fn mark(&mut self, id: StableNodeId, bits: u16) -> bool {
        self.mark_with_origin(id, bits, MarkOrigin::General)
    }

    fn mark_with_origin(&mut self, id: StableNodeId, bits: u16, origin: MarkOrigin) -> bool {
        if !matches!(origin, MarkOrigin::LayoutMove)
            && (matches!(origin, MarkOrigin::Scroll)
                || bits & (DirtyMask::INPUT | DirtyMask::ACCESSIBILITY | DirtyMask::MOVED) != 0)
        {
            self.invalidation.origin_only_blocked.insert(id);
        }
        let semantic = !matches!(origin, MarkOrigin::LayoutMove)
            && (matches!(origin, MarkOrigin::Scroll)
                || bits
                    & (DirtyMask::ACCESSIBILITY
                        | DirtyMask::STYLE
                        | DirtyMask::TEXT
                        | DirtyMask::STATE
                        | DirtyMask::TRANSFORM
                        | DirtyMask::FOCUS_IME)
                    != 0);
        if semantic {
            // A later layout-only movement must not turn a semantic edit
            // into cache evidence: both mark ACCESSIBILITY, and the other
            // semantic bits are not in the move-only mask. A parent's
            // projected child list also depends on what children are hidden
            // or clipped, so evict cached ancestors too. Absence of an entry
            // is enough here; the cold projection will run from current
            // state even if the parent's own box only moves later.
            if !self.invalidation.accessibility_cache.borrow().is_empty() {
                let mut cursor = Some(id);
                while let Some(at) = cursor {
                    self.invalidation.accessibility_cache.get_mut().remove(&at);
                    cursor = self
                        .nodes
                        .get(at)
                        .and_then(|record| record.hierarchy.parent);
                }
            }
        }
        if bits & DirtyMask::INPUT != 0 {
            self.hit_index.non_scroll_hit_dirty.insert(id);
            self.hit_index.region_epoch = self.hit_index.region_epoch.wrapping_add(1);
        }
        // Internal callers that only have a dirty bit still publish an
        // explicit runtime-wide invalidation, merged into any narrower entry
        // a typed mutation authority already installed.
        if bits & DirtyMask::LAYOUT != 0 {
            self.queue_layout_invalidation(
                id,
                LayoutInvalidation::new(
                    LayoutInvalidationSource::Runtime,
                    InvalidationReason::UNKNOWN,
                    InvalidationKind::ALL,
                    LayoutStyleChange::ALL,
                    LayoutDependencyFootprint::ALL,
                ),
            );
        }
        self.mark_keeping_render_reason(id, bits, origin, true)
    }

    /// [`Self::mark`] for a box layout only moved: its render mark does not
    /// say the rest of its extracted record changed. What does reuse that
    /// record is still decided by `render_moved_epoch`, which only a result
    /// placed again from its own geometry sets.
    fn mark_moved(&mut self, id: StableNodeId, bits: u16) -> bool {
        debug_assert_eq!(bits & DirtyMask::LAYOUT, 0, "a move is not a layout cause");
        if bits & DirtyMask::INPUT != 0 {
            self.hit_index.non_scroll_hit_dirty.insert(id);
            self.hit_index.region_epoch = self.hit_index.region_epoch.wrapping_add(1);
        }
        self.mark_keeping_render_reason(id, bits, MarkOrigin::LayoutMove, false)
    }

    fn mark_keeping_render_reason(
        &mut self,
        id: StableNodeId,
        bits: u16,
        origin: MarkOrigin,
        set_render_full: bool,
    ) -> bool {
        if set_render_full && (bits & DirtyMask::RENDER != 0) {
            self.record_mut(id).render_full_epoch = self.invalidation.render_epoch.get();
        }
        if bits & DirtyMask::LAYOUT != 0 {
            self.note_layout_source_change();
        }
        let bits = if bits & DirtyMask::INPUT == 0 {
            bits
        } else {
            match origin {
                MarkOrigin::LayoutMove => bits,
                MarkOrigin::Scroll => bits | DirtyMask::INPUT_SCROLLED,
                MarkOrigin::General => bits | DirtyMask::INPUT_ELSEWHERE,
            }
        };
        let changed = self.record_mut(id).dirty.insert(bits);
        if changed {
            self.invalidation.dirty_entities.insert(id);
            self.invalidation.pending_work_revision =
                self.invalidation.pending_work_revision.saturating_add(1);
        }
        changed
    }
}

/// Adds counts observed between drains onto `counters`. They carry no live
/// entity count, so `counters` keeps its own.
fn add_pending_counts(counters: &mut WorkCounters, mut pending: WorkCounters) {
    pending.entities_total = counters.entities_total;
    counters.accumulate(pending);
}

/// What a virtual list's pass cost (Issue #262). Counted into the next
/// drain: the frame that lays the pass's commits out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VirtualRowCounts {
    /// Row extents that moved in the row index.
    pub metric_updates: usize,
    /// Row index entries written since the list last placed its rows.
    pub prefix_index_updates: usize,
    /// Mounted rows the list took a new height from.
    pub rows_remeasured: usize,
    /// Mounted rows whose placement the list patched.
    pub rows_repositioned: usize,
    /// Logical rows looked up, by index or by key.
    pub logical_rows_scanned: usize,
    /// Moves of the list's total height.
    pub scroll_extent_updates: usize,
    /// Rows created for the window.
    pub rows_materialized: usize,
}

/// A typography scale text can be set at: a positive finite number.
fn valid_text_scale(scale: f32) -> bool {
    scale.is_finite() && scale > 0.0
}

/// What a box whose own metrics moved can move: its intrinsic size and
/// baseline, read by its parent, and the siblings and context around it.
const METRIC_EXPORTS: LayoutDependencyFootprint = LayoutDependencyFootprint::intrinsic_container()
    .union(LayoutDependencyFootprint::EXPORTS_BASELINE)
    .union(LayoutDependencyFootprint::DEPENDS_ON_SIBLING_PREFIX)
    .union(LayoutDependencyFootprint::CONTEXT_LOCAL_COUPLING);

/// Which result chain a walk is: one that drops results, or one that hides
/// them until publish confirms them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ResultChainWalk {
    Clear,
    Suppress,
}

fn definite_fixed_border(style: &LayoutStyle) -> bool {
    matches!(style.width, Some(LengthSpec::Px(value)) if value.is_finite() && value >= 0.0)
        && matches!(style.height, Some(LengthSpec::Px(value)) if value.is_finite() && value >= 0.0)
        && style.min_width.is_none()
        && style.max_width.is_none()
        && style.min_height.is_none()
        && style.max_height.is_none()
}

/// The writing mode and direction a node lays out in: its own
/// `writing-mode` / `direction`, or else its parent's — inherited, as CSS
/// inherits them.
///
/// The layout style carries only what a node declares; the record carries
/// what it inherits ([`NodeRecord::inherited_writing`], written when
/// styles resolve). Reading the declared value first keeps a node that
/// sets its own writing mode right even before its style has been
/// resolved.
fn record_writing(record: &NodeRecord) -> nana_ui_core::WritingContext {
    let declared = &record.resolved_layout;
    let inherited = record.inherited_writing;
    nana_ui_core::WritingContext::used(
        declared.writing_mode.unwrap_or(inherited.mode),
        declared.dir.unwrap_or(inherited.direction),
        declared
            .text_ext
            .text_orientation
            .unwrap_or(record.inherited_orientation),
    )
}

/// [`UiWorld::containing_writing`] for a record already in hand: what it
/// inherits is its parent's writing context. A root is its own containing
/// block's frame.
fn record_containing_writing(record: &NodeRecord) -> nana_ui_core::WritingContext {
    if record.hierarchy.parent.is_some() {
        let parent = record.inherited_writing;
        nana_ui_core::WritingContext::used(
            parent.mode,
            parent.direction,
            record.inherited_orientation,
        )
    } else {
        record_writing(record)
    }
}

/// What a layout pass reads of a node ([`UiWorld::layout_input_view`]):
/// [`LayoutInput`] borrowing the record's child list and, where it can, its
/// layout style. The rare modal part is asked for where it is used
/// ([`UiWorld::modal_layout_input`]): a pass's table holds one of these per
/// node it reads, and 48 bytes keep a slot at 56.
#[derive(Debug)]
pub(crate) struct LayoutInputView<'a> {
    pub children: &'a Arc<Vec<StableNodeId>>,
    pub style: LayoutStyleRef<'a>,
    /// What measurement asks of [`Self::style`], decided once per style.
    pub facts: crate::layout_engine::StyleFacts,
    pub writing: nana_ui_core::WritingContext,
    pub containing_writing: nana_ui_core::WritingContext,
    pub text_metrics: Option<crate::TextMetrics>,
}

/// A node's layout style as a pass holds it: borrowed from the world, or an
/// owned handle where the pass derived it (motion, overlays, a hidden box).
#[derive(Debug)]
pub(crate) enum LayoutStyleRef<'a> {
    Borrowed(&'a Arc<nana_ui_core::LayoutStyle>),
    Owned(Arc<nana_ui_core::LayoutStyle>),
}

impl LayoutStyleRef<'_> {
    /// An owned handle, for a caller that keeps the style past the borrow.
    pub(crate) fn to_arc(&self) -> Arc<nana_ui_core::LayoutStyle> {
        Arc::clone(self.arc())
    }

    /// The handle, wherever it lives.
    pub(crate) fn arc(&self) -> &Arc<nana_ui_core::LayoutStyle> {
        match self {
            Self::Borrowed(style) => style,
            Self::Owned(style) => style,
        }
    }

    /// The same style for as long as the world is borrowed: a copy of the
    /// borrow, or another handle to the owned one.
    pub(crate) fn shared<'b>(&self) -> LayoutStyleRef<'b>
    where
        Self: 'b,
    {
        match self {
            Self::Borrowed(style) => LayoutStyleRef::Borrowed(style),
            Self::Owned(style) => LayoutStyleRef::Owned(Arc::clone(style)),
        }
    }

    /// A borrow of this style for as long as `self` is borrowed.
    pub(crate) fn reborrow(&self) -> LayoutStyleRef<'_> {
        LayoutStyleRef::Borrowed(self.arc())
    }
}

impl std::ops::Deref for LayoutStyleRef<'_> {
    type Target = nana_ui_core::LayoutStyle;

    fn deref(&self) -> &Self::Target {
        self.arc()
    }
}

impl AsRef<nana_ui_core::LayoutStyle> for LayoutStyleRef<'_> {
    fn as_ref(&self) -> &nana_ui_core::LayoutStyle {
        self
    }
}

const IDENTITY_AFFINE: [f32; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PresenceFlags {
    visual_roles: crate::VisualRole,
    clip: bool,
    z_index: bool,
    /// The node's own style is inert.
    inert: bool,
    /// An open triggered menu, whose surface hangs above the page.
    triggered: bool,
    /// An open select menu, which paints above the page.
    select_menu: bool,
    /// Style resolves against the viewport (`position: fixed`, `vw` / `vh`).
    viewport: bool,
}

impl PresenceFlags {
    const NONE: Self = Self {
        visual_roles: crate::VisualRole::NONE,
        clip: false,
        z_index: false,
        inert: false,
        triggered: false,
        select_menu: false,
        viewport: false,
    };
}

fn bump_presence(count: &mut usize, was_present: bool, now_present: bool) {
    if was_present == now_present {
        return;
    }
    if now_present {
        *count = count.saturating_add(1);
    } else {
        *count = count.saturating_sub(1);
    }
}

fn apply_triggered_overlay(
    layout: &mut nana_ui_core::LayoutStyle,
    overlay: crate::TriggeredMenuOverlay,
) {
    layout.position = PositionSpec::Fixed;
    layout.width = Some(if overlay.fit_content {
        LengthSpec::MaxContent
    } else {
        LengthSpec::Px((overlay.width - overlay.padding * 2.0).max(0.0))
    });
    layout
        .z_index
        .get_or_insert(crate::popover::MENU_OVERLAY_Z_INDEX);
}

fn text_intrinsic_changed(previous: TextMetrics, next: TextMetrics) -> bool {
    // Baseline is an exported metric consumed by baseline-aligned parents.
    // Width/height-only comparison lets a baseline-only shape update leave a
    // retained placement plan stale even though the child still needs to
    // participate in the parent's formatting-context solve.
    previous.width != next.width || previous.height != next.height || previous.ascent != next.ascent
}

pub(crate) fn intersect_layout_boxes(left: LayoutBox, right: LayoutBox) -> Option<LayoutBox> {
    let x = left.x.max(right.x);
    let y = left.y.max(right.y);
    let right_edge = (left.x + left.width).min(right.x + right.width);
    let bottom_edge = (left.y + left.height).min(right.y + right.height);
    (right_edge > x && bottom_edge > y).then_some(LayoutBox {
        x,
        y,
        width: right_edge - x,
        height: bottom_edge - y,
    })
}

/// A box's overflow clip and containing block: the two anchors that follow
/// from its ancestors' (see [`UiWorld::anchor_pair_memo`]).
#[derive(Clone, Copy)]
struct AnchorPair {
    clip: Option<StableNodeId>,
    containing_block: Option<StableNodeId>,
}

/// The boxes a result names around its node; see [`UiWorld::layout_anchors`].
#[derive(Clone, Copy, PartialEq)]
struct LayoutAnchors {
    clip: Option<StableNodeId>,
    clip_parent: Option<StableNodeId>,
    containing_block: Option<StableNodeId>,
}

impl LayoutAnchors {
    fn recorded_in_meta(self, meta: &PublishedLayoutMeta) -> bool {
        meta.clip() == self.clip
            && meta.clip_parent() == self.clip_parent
            && meta.containing_block() == self.containing_block
    }
}

fn text_content_part_width(meta: &PublishedLayoutMeta) -> Option<f32> {
    if let Some(ext) = meta.ext.as_ref() {
        ext.parts.iter().find_map(|part| {
            (part.kind == crate::LayoutPartKind::TextContent).then_some(part.bounds.width)
        })
    } else if meta.single_text_source != TEXT_SOURCE_NONE_SENTINEL {
        Some(meta.inline_text_box().width)
    } else {
        None
    }
}

/// The kind of every child fragment of `node`: what its children take part
/// in. Layout records the context it ran; before it has, the style alone
/// answers provisionally.
fn child_fragment_kind(node: &NodeRecord) -> crate::LayoutFragmentKind {
    node.layout_context
        .unwrap_or_else(|| crate::FormattingContextKind::from_display(&node.resolved_layout))
        .child_fragment_kind()
}

/// The context `node` lays out its own content in. A container reports what
/// layout ran; a leaf with text runs its own lines, which belong to the text
/// engine, not to layout nodes; an empty leaf establishes none.
fn established_context(node: &NodeRecord) -> Option<crate::FormattingContextKind> {
    if !node.hierarchy.children.is_empty() {
        return node.layout_context;
    }
    record_has_text(node).then_some(crate::FormattingContextKind::Inline)
}

fn record_has_text(node: &NodeRecord) -> bool {
    matches!(node.kind.as_ref(), NodeKind::Text) || node.has_text
}

fn union_layout_boxes(left: LayoutBox, right: LayoutBox) -> LayoutBox {
    let x = left.x.min(right.x);
    let y = left.y.min(right.y);
    let right_edge = (left.x + left.width).max(right.x + right.width);
    let bottom_edge = (left.y + left.height).max(right.y + right.height);
    LayoutBox {
        x,
        y,
        width: (right_edge - x).max(0.0),
        height: (bottom_edge - y).max(0.0),
    }
}

/// Drain/layout shaper adapter. `UiWorld::shape_text` and
/// `shape_text_for_layout` construct this around the host `TextShaper`
/// (`MeasureTextShaper`, `NanaTextShaper`, …). It is not a test-only wrapper:
/// empty-state / modal / presentation helpers also call `self.shape` on it.
fn initial_interaction(kind: &NodeKind) -> InteractionState {
    match kind {
        NodeKind::Text | NodeKind::Comment => InteractionState {
            pointer_events: false,
            focusable: false,
        },
        NodeKind::Document | NodeKind::Element { .. } => InteractionState::default(),
    }
}

fn validate_text_metrics(id: StableNodeId, metrics: TextMetrics) -> Result<(), UiWorldError> {
    if !metrics.width.is_finite()
        || !metrics.height.is_finite()
        || metrics.width < 0.0
        || metrics.height < 0.0
    {
        return Err(UiWorldError::InvalidText(id));
    }
    Ok(())
}

fn node_presentation_eq(left: &NodeStyle, right: &NodeStyle) -> bool {
    left.interaction == right.interaction
        && left.text_horizontal_alignment == right.text_horizontal_alignment
        && left.text_vertical_alignment == right.text_vertical_alignment
        && left.painter == right.painter
        && left.theme_patch == right.theme_patch
}

/// Equal but for transforms, the cursor and inertness (each marked on its
/// own), given whether the presentations are equal (`node_presentation_eq`)
/// and what changed in layout.
fn style_excluding_transform_and_cursor_eq(
    presentation_eq: bool,
    changed: nana_ui_core::LayoutStyleChange,
) -> bool {
    use nana_ui_core::LayoutStyleChange as Change;
    presentation_eq
        && changed
            .difference(Change::TRANSFORM.union(Change::CURSOR).union(Change::INERT))
            .is_empty()
}

/// Whether two layouts differ in a layout field a renderer reads off the
/// style its record carries (`ExtractedNode::source_style`). A write that
/// changes one hands the node back in full whether or not its box moves for
/// it; a write of any other field only layout resolves leaves the record
/// with that field as it was extracted.
///
/// The whole of what a renderer reads there, of the fields only layout
/// resolves (`LayoutStyleChange::GEOMETRY`):
///
/// - `position`: whether the box follows a scroll, stays with the window,
///   or sticks, and whether it is taken out of flow;
/// - `overflow_x`, `overflow_y`: what the box clips, whether it scrolls,
///   and where a sticky box below it stops looking for its scrollport;
/// - whether `display` is `Inline`: an inline box between a sticky box and
///   its scrollport is not what the sticky box is held within;
/// - the physical padding (`padding` and its four sides): where the text
///   of the box is painted within it, and the pivot of a transform about
///   the content box;
/// - of a sticky box, its insets (`offset_top`, `offset_right`,
///   `offset_bottom`, `offset_left`), its margins (`margin` and its four
///   sides) and its `logical_edges`: where it sticks and how far it stays
///   from the edges of what holds it. A sticky box above another is read
///   the same way, being sticky itself.
///
/// Of a box that is not sticky no renderer reads the insets or the margins
/// -- layout has already resolved them into where the box is -- so a frame
/// that moves a box by writing its inset hands it back as a move. A box
/// that becomes sticky changes `position`, so its record is extracted then
/// with the insets and margins it has.
///
/// A renderer that comes to read another such field off the record (sizes
/// and their limits, gaps, alignment, flow, grid, writing, `anchor`, the
/// insets or margins of a box that is not sticky) adds it here first:
/// until it does, the record may hold that field as it was before the last
/// write. The check of what a renderer keeps (`record_style_read` in
/// `world/extraction.rs`) lists the same fields a second time, so that one
/// dropped here is found; the two change together.
pub(crate) fn record_style_read_differs(
    a: &nana_ui_core::LayoutStyle,
    b: &nana_ui_core::LayoutStyle,
) -> bool {
    let inline = |layout: &nana_ui_core::LayoutStyle| {
        layout.display == Some(nana_ui_core::DisplaySpec::Inline)
    };
    a.position != b.position
        || a.overflow_x != b.overflow_x
        || a.overflow_y != b.overflow_y
        || inline(a) != inline(b)
        || a.padding != b.padding
        || a.padding_top != b.padding_top
        || a.padding_right != b.padding_right
        || a.padding_bottom != b.padding_bottom
        || a.padding_left != b.padding_left
        || (b.position == nana_ui_core::PositionSpec::Sticky
            && (a.offset_top != b.offset_top
                || a.offset_right != b.offset_right
                || a.offset_bottom != b.offset_bottom
                || a.offset_left != b.offset_left
                || a.margin != b.margin
                || a.margin_top != b.margin_top
                || a.margin_right != b.margin_right
                || a.margin_bottom != b.margin_bottom
                || a.margin_left != b.margin_left
                || a.logical_edges != b.logical_edges))
}

/// The kinds of change [`record_style_read_differs`] can be true of: a
/// write of no field of these kinds does not ask.
const RECORD_STYLE_READ_KINDS: nana_ui_core::LayoutStyleChange =
    nana_ui_core::LayoutStyleChange::POSITION
        .union(nana_ui_core::LayoutStyleChange::SCROLL)
        .union(nana_ui_core::LayoutStyleChange::FLOW_STRUCTURE)
        .union(nana_ui_core::LayoutStyleChange::SPACING);

/// True when the write leaves the node's extracted record as a renderer
/// reads it: it changes only fields layout resolves into a box, and none a
/// renderer reads off the record ([`record_style_read_differs`]). A field
/// paint also reads off the style (border widths and styles, how text
/// breaks, aligns and ends) is not one, since changing it alone may leave
/// every box in place and still change the pixels. The record then holds
/// those fields as they were when it was extracted, until something else
/// hands the node back. Transforms and the cursor ride along without
/// counting. `presentation_eq` is `node_presentation_eq` of the two styles,
/// `previous` and `next` their resolved layouts.
fn style_change_keeps_extracted_record(
    presentation_eq: bool,
    changed: nana_ui_core::LayoutStyleChange,
    previous: &nana_ui_core::LayoutStyle,
    next: &nana_ui_core::LayoutStyle,
) -> bool {
    use nana_ui_core::LayoutStyleChange as Change;
    if !presentation_eq
        || (changed.intersects(RECORD_STYLE_READ_KINDS)
            && record_style_read_differs(previous, next))
    {
        return false;
    }
    changed.intersects(Change::LAYOUT)
        && changed
            .difference(
                Change::GEOMETRY
                    .union(Change::TRANSFORM)
                    .union(Change::CURSOR)
                    .union(Change::INERT),
            )
            .is_empty()
}

/// Own box, padding, fragment, and clip. Child placements stay on the children,
/// so a parent republished only for those must not patch hit testing from the root.
fn layout_result_projects_new_geometry(
    previous: &PublishedLayoutMeta,
    next: &PublishedLayoutMeta,
) -> bool {
    // `geometry_eq` with the containing block and dependencies left out, field by field so a box that moved answers
    // before any list is compared.
    let own_changed = previous.width != next.width
        || previous.height != next.height
        || previous.padding_box() != next.padding_box()
        || previous.content_box != next.content_box
        || previous.first_baseline() != next.first_baseline()
        || previous.last_baseline() != next.last_baseline()
        || previous.overflow_box() != next.overflow_box()
        || previous.scroll_extent() != next.scroll_extent()
        || previous.clip() != next.clip()
        || previous.clip_parent() != next.clip_parent()
        || previous.formatting_context != next.formatting_context
        || previous.participation != next.participation;
    // A result holds nothing of where its children sit: a child whose box
    // moved publishes and projects itself, and its parent is not marked.
    own_changed || !previous.fragments_and_parts_eq(next)
}

/// Whether `next` changes more of [`layout_result_projects_new_geometry`]
/// than the scroll extent, scroll metrics, overflow and baselines: the box,
/// its inner boxes, its clip links, its context or its own fragments and
/// parts. A result that changes only those leaves what the box clips cut by
/// the same box.
fn layout_result_reshapes(previous: &PublishedLayoutMeta, next: &PublishedLayoutMeta) -> bool {
    previous.width != next.width
        || previous.height != next.height
        || previous.padding_box() != next.padding_box()
        || previous.content_box != next.content_box
        || previous.clip() != next.clip()
        || previous.clip_parent() != next.clip_parent()
        || previous.formatting_context != next.formatting_context
        || previous.participation != next.participation
        || !previous.fragments_and_parts_eq(next)
}

/// Classify a style mutation at the layout authority boundary: the
/// dependency classes the retained frontier consumes, from what changed.
/// `aspect_ratio` says the node ties its two axes, so a size on one moves
/// the other. `parent_line` is the direction of the line the node sits in,
/// along which a flex factor sizes it; `None` when the node has no parent.
/// Whether an item's size along its parent's line, `line` the constraint
/// that runs along it, is what the line leaves it: a grow factor, or a fill.
/// A sibling's size moving along the line moves such an item's too. An item
/// sized by its content or a length of its own stays (a shrink on overflow
/// is left to its memo, keyed by the extent it is offered).
fn flexes_along(style: &nana_ui_core::LayoutStyle, line: LayoutDependencyFootprint) -> bool {
    let size = if line == LayoutDependencyFootprint::CONSUMES_PARENT_INLINE_CONSTRAINT {
        style.width
    } else {
        style.height
    };
    style.flex_grow.is_some_and(|grow| grow > 0.0) || size == Some(LengthSpec::Fill)
}

fn layout_style_invalidation(
    changed: nana_ui_core::LayoutStyleChange,
    aspect_ratio: bool,
    parent_line: Option<nana_ui_core::FlexDirection>,
) -> LayoutInvalidation {
    use nana_ui_core::LayoutStyleChange as Change;
    if !changed.intersects(Change::LAYOUT) {
        return LayoutInvalidation::none();
    }
    let writing = changed.intersects(Change::WRITING);
    let spacing = changed.intersects(Change::SPACING);
    let sizing = changed.intersects(Change::SIZING);
    let position = changed.intersects(Change::POSITION);
    let grid = changed.intersects(Change::GRID);
    let flow = changed.intersects(Change::FLOW) || grid;
    let alignment = changed.intersects(Change::ALIGNMENT);
    let typography = changed.intersects(Change::TEXT_LAYOUT);
    let scroll = changed.intersects(Change::SCROLL);
    // Border widths and styles take or give room without a group of their
    // own: classified as everything, as before.
    let fields = changed.intersection(Change::LAYOUT);

    let mut kind = if position
        && !sizing
        && !spacing
        && !flow
        && !alignment
        && !typography
        && !writing
        && !scroll
    {
        InvalidationKind::PLACEMENT
    } else {
        InvalidationKind::MEASURE.union(InvalidationKind::PLACEMENT)
    };
    if writing {
        kind = kind.union(InvalidationKind::WRITING_CONTEXT);
    }
    if scroll {
        kind = kind.union(InvalidationKind::SCROLL_OVERFLOW);
    }
    let mut footprint = LayoutDependencyFootprint::DEPENDS_ON_CHILD_METRICS
        .union(LayoutDependencyFootprint::EXPORTS_INTRINSIC_INLINE)
        .union(LayoutDependencyFootprint::EXPORTS_INTRINSIC_BLOCK);
    if typography {
        footprint = footprint
            .union(LayoutDependencyFootprint::EXPORTS_BASELINE)
            .union(LayoutDependencyFootprint::DEPENDS_ON_SIBLING_PREFIX)
            .union(LayoutDependencyFootprint::CONTEXT_LOCAL_COUPLING);
    }
    if sizing || spacing || flow || alignment {
        footprint = footprint
            .union(LayoutDependencyFootprint::DEPENDS_ON_SIBLING_PREFIX)
            .union(LayoutDependencyFootprint::CONTEXT_LOCAL_COUPLING);
        // The constraint the node hands its children moves on the axis the
        // write sized: a width the inline one, a height the block one, a flex
        // factor the one its parent's line runs along. Spacing, alignment and
        // the shape of the flow move both, and so does a size on a box whose
        // aspect ratio ties its axes.
        let factors_only = flow && !changed.intersects(Change::FLOW_SHAPE);
        let both = spacing
            || alignment
            || aspect_ratio
            || (flow && !factors_only)
            || (factors_only && parent_line.is_none());
        let along = |line: nana_ui_core::FlexDirection| factors_only && parent_line == Some(line);
        if both
            || changed.intersects(Change::SIZING_WIDTH)
            || along(nana_ui_core::FlexDirection::Row)
        {
            footprint =
                footprint.union(LayoutDependencyFootprint::CONSUMES_PARENT_INLINE_CONSTRAINT);
        }
        if both
            || changed.intersects(Change::SIZING_HEIGHT)
            || along(nana_ui_core::FlexDirection::Column)
        {
            footprint =
                footprint.union(LayoutDependencyFootprint::CONSUMES_PARENT_BLOCK_CONSTRAINT);
        }
    }
    if position {
        footprint = footprint.union(LayoutDependencyFootprint::DEPENDS_ON_CONTAINING_BLOCK);
    }
    if writing {
        footprint = footprint.union(LayoutDependencyFootprint::DEPENDS_ON_WRITING_CONTEXT);
    }
    let mut reason = InvalidationReason::STYLE;
    if writing {
        reason = reason.union(InvalidationReason::WRITING);
    }
    if scroll {
        reason = reason.union(InvalidationReason::SCROLL);
    }
    LayoutInvalidation::new(
        LayoutInvalidationSource::Author,
        reason,
        kind,
        fields,
        footprint,
    )
}

mod block_stretch;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod cold_match;
mod deep_walk_tests;
mod hung_from_moved;
mod line_box_memo;
mod list_item_tooltip;
mod mount_under_narrow_row;
mod pending_causes;
#[cfg(test)]
mod placement_commit;
#[cfg(any(test, feature = "test-support"))]
pub(crate) mod product_frame;
mod reflow_oracle;
#[cfg(test)]
mod tests;
