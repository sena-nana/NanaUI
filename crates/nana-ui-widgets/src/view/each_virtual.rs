//! A keyed list whose rows exist only while they are in view.
//!
//! [`each`](super::each) builds every row, which is right for tens or
//! hundreds of them and wrong for tens of thousands: every row is nodes,
//! bindings and a scope, about 2–3 KB live. [`each_virtual`] lays rows out at
//! a fixed height inside a `ScrollView` and builds only those the viewport
//! (plus overscan) covers, through the retained virtual list the Runtime
//! already has: a row scrolled away is despawned with its scope, a row that
//! holds focus or an IME composition is kept. With [`EachVirtual::measured`]
//! rows size to their content, the given height only an estimate.
//! [`EachVirtual::within`] lets the rows scroll with an ancestor
//! `ScrollView` (a page's) instead of one of their own, and
//! [`EachVirtual::grid`] flows items into as many columns as fit. A column
//! change rebuilds grid rows, so their internal node IDs may change; focus
//! follows the same item key and relative descendant path. Geometry changes
//! that keep the grid grouping keep the mounted nodes themselves.

use std::borrow::Cow;
use std::cell::Cell;
use std::hash::Hash;
use std::marker::PhantomData;
use std::ops::Range;
use std::panic::Location;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};

use crate::virtual_list::{VirtualAlignment, VirtualListLayout};
use crate::virtualize_retained::VirtualListItems;
use hashbrown::{HashMap, HashSet};
use nana_ui_runtime::__framework::world_component_layout_box;

use nana_ui_core::{
    AlignSpec, LengthSpec, SelectionGesture, SelectionOrder, SelectionState, SelectionStep,
};
use nana_ui_runtime::__framework::view::node::{
    AnyView, IntoView, NodeRef, StructuralBinding, UNBUILT, ViewBuilder, widget,
};
use nana_ui_runtime::__framework::view::reactive::{
    self, Computed, EffectKey, EffectTarget, Readable, ScopeKey, Signal,
};
use nana_ui_runtime::__framework::view::structural::{build_scoped, build_under, container};
use nana_ui_runtime::__framework::view::style::{ContainerStyle, container_styles};
use nana_ui_runtime::{
    AppContext, Entity, FrameworkError, List, ListSelectionRequested, ScrollAnchor, ScrollAxes,
    ScrollChanged, ScrollLaidOut, ScrollOffset, ScrollView, ScrollViewportChanged, StableNodeId,
    Stack,
};

/// Where the rows scroll.
enum Container {
    /// A `ScrollView` of the list's own.
    Own(Box<ScrollView>),
    /// An ancestor's, known once it is built.
    Within(NodeRef),
    /// Automatically resolve the nearest enclosing [`ScrollView`] via
    /// [`super::scroll_context::nearest_scroll_context`] or the retained
    /// ancestor chain.
    WithinNearest,
}

/// [`EachVirtual::grid`]: columns at least `min_width` wide, `gap` apart
/// both ways.
#[derive(Clone, Copy)]
struct Grid {
    min_width: f32,
    gap: f32,
    gap_theme: Option<nana_ui_core::SpacingStep>,
}

/// Only geometry dependencies: a palette change leaves this computed equal
/// and does not schedule a virtual measurement pass.
#[derive(Clone, PartialEq)]
struct ThemeGeometry {
    spacing: nana_ui_core::SpacingTokens,
    typography: nana_ui_core::TypographyTokens,
    metrics: nana_ui_core::ThemeMetrics,
    border: nana_ui_core::BorderTokens,
}
impl ThemeGeometry {
    fn read(theme: &nana_ui_core::CompiledTheme) -> Self {
        Self {
            spacing: theme.spacing(),
            typography: theme.typography(),
            metrics: theme.metrics(),
            border: theme.border(),
        }
    }
}

/// What the virtual list places: one item, or one grid row of them.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Unit<K> {
    Item(K),
    /// A grid row, by its column count and the keys in it.
    ///
    /// Keep the keys themselves instead of a hash. A hash was used here as a
    /// compact identity, but collisions could make a changed row reuse the
    /// previous row's retained scope and state.
    Row {
        columns: usize,
        keys: Vec<K>,
    },
}

/// A selection request emitted by [`EachVirtual::on_select`] with the
/// keyed item that received the pointer or keyboard trigger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VirtualSelectionRequest<K> {
    pub key: K,
    pub gesture: SelectionGesture,
    pub step: Option<SelectionStep>,
}

impl<K: Eq + Hash + Clone> VirtualSelectionRequest<K> {
    /// Apply this request to `selection` over `order`, using
    /// [`SelectionState::navigate`] when [`Self::step`] is present on a
    /// keyboard move and [`SelectionState::apply`] otherwise. Returns whether
    /// `selection` changed.
    pub fn apply_to<O: SelectionOrder<K> + ?Sized>(
        &self,
        selection: &mut SelectionState<K>,
        order: &O,
    ) -> bool {
        if let (Some(step), SelectionGesture::Move(modifiers)) = (self.step, self.gesture) {
            if selection.current().is_none()
                && !matches!(step, SelectionStep::First | SelectionStep::Last)
            {
                selection.set_current(self.key.clone());
            }
            selection.navigate(step, modifiers, order).is_some()
        } else {
            selection.apply(self.gesture, self.key.clone(), order)
        }
    }
}

/// The height expected of one item's row: see [`EachVirtual::row_estimate`].
type RowEstimate<T> = Box<dyn Fn(&T) -> f32 + Send + 'static>;

/// `v-for` over many rows: see the module docs.
pub struct EachVirtual<T, K, S, KF, RF> {
    items: S,
    key_fn: KF,
    row_fn: RF,
    row_height: f32,
    row_gap: f32,
    row_gap_theme: Option<nana_ui_core::SpacingStep>,
    measured: bool,
    row_estimate: Option<RowEstimate<T>>,
    overscan: f32,
    container: Container,
    grid: Option<Grid>,
    style: ContainerStyle,
    list_ref: Option<VirtualListRef<K>>,
    multiselectable: bool,
    on_select: Option<Box<dyn FnMut(&VirtualSelectionRequest<K>) + Send + 'static>>,
    key: Option<Cow<'static, str>>,
    site: &'static Location<'static>,
    _types: PhantomData<fn(T) -> K>,
}

/// Keyed list over `items` whose rows, `row_height` tall, are built only
/// while they are in view. Duplicate keys after the first are skipped.
#[track_caller]
pub fn each_virtual<T, K, S, KF, RF, V>(
    items: S,
    key: KF,
    row_height: f32,
    row: RF,
) -> EachVirtual<T, K, S, KF, RF>
where
    T: Clone + Send + 'static,
    K: Eq + Hash + Clone + Send + 'static,
    S: Readable<Vec<T>>,
    KF: Fn(&T) -> K + Send + 'static,
    RF: Fn(T) -> V + Send + 'static,
    V: IntoView,
{
    EachVirtual {
        items,
        key_fn: key,
        row_fn: row,
        row_height: row_height.max(1.0),
        row_gap: f32::default(),
        row_gap_theme: None,
        measured: false,
        row_estimate: None,
        overscan: row_height.max(1.0) * 4.0,
        container: Container::Own(Box::new(ScrollView::new(ScrollAxes::Vertical))),
        grid: None,
        style: ContainerStyle::default(),
        list_ref: None,
        multiselectable: false,
        on_select: None,
        key: None,
        site: Location::caller(),
        _types: PhantomData,
    }
}

impl<T, K, S, KF, RF> EachVirtual<T, K, S, KF, RF> {
    /// How far past the viewport rows are kept built, in pixels (default:
    /// four rows).
    pub fn overscan(mut self, overscan: f32) -> Self {
        self.overscan = overscan.max(0.0);
        self
    }

    /// Rows size to their content; the row height given is the estimate for
    /// rows not measured yet. Each layout pass that shows new rows is
    /// followed by one that places them at their measured heights, keeping
    /// the row at the top of the viewport where it is.
    pub fn measured(mut self) -> Self {
        self.measured = true;
        self
    }

    /// Each item's own expected row height, in place of the one given for all
    /// of them; one that is not a finite number falls back to that. For rows
    /// whose heights differ and are known up front, so scroll offsets and the
    /// scrollbar are right before the rows are built. A grid row takes its
    /// tallest item's.
    pub fn row_estimate(mut self, estimate: impl Fn(&T) -> f32 + Send + 'static) -> Self {
        self.row_estimate = Some(Box::new(estimate));
        self
    }

    /// The list's height in pixels (the scroll container's). Not with
    /// [`Self::within`].
    pub fn height(self, height: f32) -> Self {
        self.own_scroll(|scroll| {
            scroll.with_layout(|layout| layout.height = Some(LengthSpec::Px(height)))
        })
    }

    /// The list's width in pixels. Not with [`Self::within`].
    pub fn width(self, width: f32) -> Self {
        self.own_scroll(|scroll| {
            scroll.with_layout(|layout| layout.width = Some(LengthSpec::Px(width)))
        })
    }

    /// Take the space left along the parent's main axis. Not with
    /// [`Self::within`].
    pub fn grow(self) -> Self {
        self.own_scroll(|scroll| {
            scroll.with_layout(|layout| {
                layout.flex_grow = Some(1.0);
                layout.flex_shrink = Some(1.0);
                layout.flex_basis = Some(LengthSpec::Px(0.0));
            })
        })
    }

    /// The scroll container rows live in, to size or style it. It must scroll
    /// vertically.
    pub fn scroll_view(mut self, scroll: ScrollView) -> Self {
        self.container = Container::Own(Box::new(scroll));
        self
    }

    /// Scroll with `scroll`, an ancestor `ScrollView`, instead of a scroll
    /// container of the list's own: a list under a page's header and above
    /// its footer. The window is the part of that viewport the list covers,
    /// and follows it as content above the list grows or shrinks.
    pub fn within(mut self, scroll: NodeRef) -> Self {
        self.container = Container::Within(scroll);
        self
    }

    /// Scroll with the nearest enclosing [`ScrollView`] automatically, reading
    /// [`super::scroll_context::nearest_scroll_context`] when present or
    /// walking the retained ancestor chain otherwise.
    pub fn within_nearest_scroll(mut self) -> Self {
        self.container = Container::WithinNearest;
        self
    }

    /// Vertical gap between consecutive rows in a plain list, in logical
    /// pixels. Included in each row's virtualized extent so scrolling and
    /// anchoring remain exact.
    pub fn gap(mut self, gap: f32) -> Self {
        self.row_gap = gap.max(f32::default());
        self.row_gap_theme = None;
        self
    }

    /// Vertical gap between consecutive rows in a plain list, resolved from
    /// the installed theme's spacing scale.
    pub fn gap_step(mut self, step: nana_ui_core::SpacingStep) -> Self {
        self.row_gap = nana_ui_core::SpacingTokens::DEFAULT
            .resolve(step)
            .max(f32::default());
        self.row_gap_theme = Some(step);
        self
    }

    /// Flow the items into rows of as many columns at least `min_width` wide
    /// as the list's width fits, `gap` apart across and down; the row height
    /// is one grid row's (without the gap). Columns share the width equally,
    /// and a short last row keeps the others' column width.
    pub fn grid(mut self, min_width: f32, gap: f32) -> Self {
        self.grid = Some(Grid {
            min_width: min_width.max(1.0),
            gap: gap.max(0.0),
            gap_theme: None,
        });
        self
    }

    /// Grid whose column and row gaps follow the installed theme.
    pub fn grid_theme(mut self, min_width: f32, gap: nana_ui_core::SpacingStep) -> Self {
        self.grid = Some(Grid {
            min_width: min_width.max(1.0),
            gap: nana_ui_core::SpacingTokens::DEFAULT.resolve(gap),
            gap_theme: Some(gap),
        });
        self
    }

    fn own_scroll(mut self, f: impl FnOnce(ScrollView) -> ScrollView) -> Self {
        if let Container::Own(scroll) = self.container {
            self.container = Container::Own(Box::new(f(*scroll)));
        }
        self
    }

    pub fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Answer `list_ref` for this list: where each item is, which rows are
    /// built, and scrolling an item into view; see [`VirtualListRef`].
    pub fn list_ref(mut self, list_ref: VirtualListRef<K>) -> Self {
        self.list_ref = Some(list_ref);
        self
    }

    /// Announce to assistive technology that multiple items can be selected
    /// (`aria-multiselectable`), and opt the backing [`List`] into selection
    /// pointer/keyboard requests.
    pub fn multiselectable(mut self, multiselectable: bool) -> Self {
        self.multiselectable = multiselectable;
        self
    }

    /// Receive [`VirtualSelectionRequest`]s raised by pointer clicks and
    /// keyboard navigation on items in this virtual list or grid, to apply to
    /// an application-owned [`SelectionState`](nana_ui_core::SelectionState).
    pub fn on_select(
        mut self,
        handler: impl FnMut(&VirtualSelectionRequest<K>) + Send + 'static,
    ) -> Self {
        self.on_select = Some(Box::new(handler));
        self
    }

    /// Styles go on the list's box in its parent: its own `ScrollView`, or
    /// the list itself with [`Self::within`].
    fn container_style_mut(&mut self) -> &mut ContainerStyle {
        &mut self.style
    }
}

container_styles!([T, K, S, KF, RF] EachVirtual<T, K, S, KF, RF>);

/// Where each item of an [`each_virtual`] list is, measured or estimated,
/// built or not: its top and its height within the list (a grid item's are
/// its grid row's).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VirtualItem {
    pub offset: f32,
    pub extent: f32,
}

/// A handle to an [`each_virtual`] list, given to it with
/// [`EachVirtual::list_ref`]: where each item is by its key, which rows are
/// built, and scrolling an item into view. Make it where the list is made
/// (like a [`NodeRef`]; it holds the list's geometry) and clone it into the
/// handlers that use it.
///
/// Reads answer as of the list's last sync (each scroll, resize and data
/// change syncs it); before the list is built they answer `None`.
pub struct VirtualListRef<K> {
    shared: Arc<Mutex<Shared<K>>>,
}

impl<K> Clone for VirtualListRef<K> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

/// A [`VirtualListRef`] for a list whose items are keyed by `K`.
pub fn virtual_list_ref<K>() -> VirtualListRef<K> {
    VirtualListRef {
        shared: Arc::new(Mutex::new(Shared::default())),
    }
}

impl<K: Eq + Hash + Clone> VirtualListRef<K> {
    /// The lock is only held to read or swap the published geometry, never
    /// while rows are built: a row may read its list while it is built.
    fn with<R>(&self, f: impl FnOnce(&mut Shared<K>) -> R) -> R {
        f(&mut self.shared.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Where the item keyed `key` is, whether it is built or not.
    pub fn item(&self, key: &K) -> Option<VirtualItem> {
        self.with(|shared| {
            let geometry = &shared.published;
            let at = geometry.unit_of(key)?;
            Some(VirtualItem {
                offset: geometry.layout.extent(0..at),
                extent: geometry.layout.extent(at..at + 1),
            })
        })
    }

    /// The node the item's view is built in while it is built: its key
    /// scope, so `cx.resolve_assembly_path(row, "title")` finds what the row
    /// keyed `title`. `None` while the item is scrolled away.
    pub fn row(&self, key: &K) -> Option<StableNodeId> {
        self.with(|shared| shared.published.rows.get(key).copied())
    }

    /// The reading position: the item at the top of the viewport, and how
    /// far into it the top is. [`Self::scroll_to_inset`] goes back to it.
    pub fn first_visible(&self) -> Option<(K, f32)> {
        self.with(|shared| shared.published.first_visible(shared.published.offset))
    }

    /// Scroll so the item keyed `key` is in view, aligned as asked
    /// (`Nearest` moves as little as it can). Built rows around it follow.
    pub fn scroll_to(&self, key: &K, align: VirtualAlignment) {
        self.request(Request::Reveal(key.clone(), align));
    }

    /// Scroll so the top of the viewport is `inset` into the item keyed
    /// `key`: a reading position [`Self::first_visible`] gave.
    pub fn scroll_to_inset(&self, key: &K, inset: f32) {
        self.request(Request::At(key.clone(), inset.max(0.0)));
    }

    /// Scroll so `key` is in view and move keyboard focus to the focusable
    /// item built for `key` (or its first focusable descendant).
    pub fn reveal_and_focus(&self, key: &K) {
        self.request(Request::RevealFocus(key.clone(), VirtualAlignment::Nearest));
    }

    /// Resolve the business key of a mounted node inside this list (or one
    /// of its descendants), as of the list's last sync.
    pub fn key_of(&self, cx: &AppContext, node: StableNodeId) -> Option<K> {
        let mut current = Some(node);
        while let Some(id) = current {
            if let Some(key) = self.with(|shared| shared.published.item_keys.get(&id).cloned()) {
                return Some(key);
            }
            current = cx.world().parent_id(id);
        }
        None
    }

    /// How many columns the list currently lays out (`1` for a plain list).
    pub fn columns(&self) -> usize {
        self.with(|shared| shared.published.units.columns.max(1))
    }

    /// All deduplicated item keys in display order, as of the last sync.
    pub fn keys(&self) -> Vec<K> {
        self.with(|shared| shared.published.units.keys.clone())
    }

    /// Number of items in the list, as of the last sync.
    pub fn len(&self) -> usize {
        self.with(|shared| shared.published.units.keys.len())
    }

    /// Whether the list has no items, as of the last sync.
    pub fn is_empty(&self) -> bool {
        self.with(|shared| shared.published.units.keys.is_empty())
    }

    fn request(&self, request: Request<K>) {
        let wake = self.with(|shared| {
            shared.request = Some(request);
            shared.wake
        });
        if let Some(wake) = wake {
            wake.update(|at| *at += 1);
        }
    }
}

/// Where a list is asked to scroll to, by item key.
enum Request<K> {
    Reveal(K, VirtualAlignment),
    RevealFocus(K, VirtualAlignment),
    /// The viewport's top this far into the item.
    At(K, f32),
    /// Keep the item at the viewport's top where it was, `inset` into it,
    /// across a data change: only a move is a request.
    Keep(K, f32),
}

/// What each placed unit is and which items it shows. Rebuilt, and
/// published again, only when the items or a grid's column count change.
#[derive(Clone)]
struct Units<K> {
    /// What each placed unit is, in order, and the items it shows.
    units: Vec<Unit<K>>,
    members: Vec<Range<usize>>,
    index: HashMap<Unit<K>, usize>,
    /// Each item's key, in order, and its position.
    keys: Vec<K>,
    positions: HashMap<K, usize>,
    /// A grid's column count; 1 for a list.
    columns: usize,
    grid: bool,
}

impl<K> Default for Units<K> {
    fn default() -> Self {
        Self {
            units: Vec::new(),
            members: Vec::new(),
            index: HashMap::new(),
            keys: Vec::new(),
            positions: HashMap::new(),
            columns: 1,
            grid: false,
        }
    }
}

/// What the list places and where. The binding keeps its own and publishes
/// a copy to its [`VirtualListRef`] after each sync.
struct Geometry<K> {
    units: Units<K>,
    layout: VirtualListLayout,
    /// The list's own offset at the viewport's top, and the viewport's
    /// height, at the last sync.
    offset: f32,
    extent: f32,
    /// The node each built item's view is in.
    rows: HashMap<K, StableNodeId>,
    /// Reverse lookup from a mounted item root (or its slot/cell) to its key.
    item_keys: HashMap<StableNodeId, K>,
}

impl<K> Default for Geometry<K> {
    fn default() -> Self {
        Self {
            units: Units::default(),
            layout: VirtualListLayout::default(),
            offset: 0.0,
            extent: 0.0,
            rows: HashMap::new(),
            item_keys: HashMap::new(),
        }
    }
}

/// What a [`VirtualListRef`] and its list share.
struct Shared<K> {
    /// The geometry as of the list's last sync.
    published: Geometry<K>,
    request: Option<Request<K>>,
    /// Wakes the binding for a request.
    wake: Option<Signal<u64>>,
}

impl<K> Default for Shared<K> {
    fn default() -> Self {
        Self {
            published: Geometry::default(),
            request: None,
            wake: None,
        }
    }
}

impl<K: Eq + Hash + Clone> Geometry<K> {
    /// The unit an item is placed in.
    fn unit_of(&self, key: &K) -> Option<usize> {
        let units = &self.units;
        let position = *units.positions.get(key)?;
        if units.grid {
            let row = position / units.columns.max(1);
            (row < units.units.len()).then_some(row)
        } else {
            units.index.get(&Unit::Item(key.clone())).copied()
        }
    }

    /// The item at `offset` and how far into it `offset` is.
    fn first_visible(&self, offset: f32) -> Option<(K, f32)> {
        let anchor = self.layout.scroll_anchor(offset)?;
        let first = self.units.members.get(anchor.index)?.start;
        Some((self.units.keys.get(first)?.clone(), anchor.inset))
    }

    /// The list's offset a request scrolls to; `None` for one that does
    /// not move it (or whose item is gone).
    fn target(&self, request: &Request<K>) -> Option<f32> {
        let target = match request {
            Request::Reveal(key, align) | Request::RevealFocus(key, align) => self
                .layout
                .offset_for_index(self.unit_of(key)?, self.offset, self.extent, *align)?,
            // A reading position is a point in the list; the ScrollView
            // clamps it to how far its content scrolls, which for a list
            // within a page includes whatever follows the list.
            Request::At(key, inset) | Request::Keep(key, inset) => {
                let at = self.unit_of(key)?;
                (self.layout.extent(0..at) + inset.min(self.layout.extent(at..at + 1)))
                    .clamp(0.0, self.layout.total_extent())
            }
        };
        match request {
            Request::Keep(..) | Request::RevealFocus(..) if (target - self.offset).abs() < 0.5 => {
                None
            }
            _ => Some(target),
        }
    }
}

/// The items with their keys, first of each key only, and which recompute
/// made them: each recompute is a new list, equal only to itself.
struct Keyed<K, T> {
    stamp: u64,
    items: Rc<[(K, T)]>,
}

impl<K, T> Clone for Keyed<K, T> {
    fn clone(&self) -> Self {
        Self {
            stamp: self.stamp,
            items: Rc::clone(&self.items),
        }
    }
}

impl<K, T> PartialEq for Keyed<K, T> {
    fn eq(&self, other: &Self) -> bool {
        self.stamp == other.stamp
    }
}

struct EachVirtualBinding<T: 'static, K: 'static, RF> {
    /// Recomputed only when the items change, so a scroll does not visit
    /// every item.
    items: Computed<Keyed<K, T>>,
    /// The recompute of `items` the units were built from.
    synced: Option<u64>,
    row_fn: RF,
    scope: Option<ScopeKey>,
    /// Written by scroll and viewport events: the window moved.
    moved: Signal<u64>,
    /// The ancestor to scroll with; the ScrollView it names is `scroll`.
    within: Option<NodeRef>,
    /// Whether to resolve the nearest enclosing [`ScrollView`] automatically
    /// from the retained ancestor chain when `within` is `None`.
    within_nearest: bool,
    scroll: Option<Entity<ScrollView>>,
    list: Entity<List>,
    grid: Option<Grid>,
    row_gap: f32,
    row_gap_theme: Option<nana_ui_core::SpacingStep>,
    theme: Option<Computed<ThemeGeometry>>,
    state: VirtualListItems<Unit<K>, Stack>,
    /// The binding's own geometry; published to `shared` after each sync.
    geometry: Geometry<K>,
    shared: Arc<Mutex<Shared<K>>>,
    row_height: f32,
    row_estimate: Option<RowEstimate<T>>,
    measured: bool,
    overscan: f32,
    /// Bumped when the units change, so the range gate re-materializes.
    version: u64,
    /// The units version and measurement count the published geometry is a
    /// copy at.
    published: (u64, u64),
}

/// A grid regroup replaces row scopes. Preserve interaction by item identity,
/// not by its old row/column or by another item's similarly named control.
struct GridFocus<K> {
    key: K,
    path: Vec<(usize, Option<String>, nana_ui_runtime::NodeKind)>,
}

/// Every item with its key, first of each key only.
fn keyed<T: Clone, K: Eq + Hash + Clone>(
    stamp: u64,
    items: &[T],
    key_fn: impl Fn(&T) -> K,
) -> Keyed<K, T> {
    let mut seen = HashSet::with_capacity(items.len());
    Keyed {
        stamp,
        items: items
            .iter()
            .filter_map(|item| {
                let key = key_fn(item);
                seen.insert(key.clone()).then(|| (key, item.clone()))
            })
            .collect(),
    }
}

impl<T, K, RF, V> EachVirtualBinding<T, K, RF>
where
    T: Clone + Send + 'static,
    K: Eq + Hash + Clone + Send + 'static,
    RF: Fn(T) -> V + Send + 'static,
    V: IntoView,
{
    /// The keyed items; reads what the binding depends on.
    fn read(&self) -> Keyed<K, T> {
        self.moved.get();
        if let Some(theme) = self.theme {
            theme.get();
        }
        if let Some(within) = self.within {
            within.get();
        }
        self.items.get()
    }

    /// The scroll container. An ancestor's is observed once its ref names
    /// it, and again when the ref names another one (the list moved to
    /// another scroll area): the old one is let go of. The list observes
    /// them, so they end with it.
    fn scroll(
        &mut self,
        cx: &mut AppContext,
    ) -> Result<Option<Entity<ScrollView>>, FrameworkError> {
        let named = if let Some(within) = self.within {
            within.get_untracked().filter(|id| cx.world().contains(*id))
        } else if self.within_nearest {
            let mut ancestor = cx.world().parent_id(self.list.stable_id());
            let mut found = None;
            while let Some(id) = ancestor {
                if cx
                    .read(Entity::<ScrollView>::from_stable_id(id), |_| ())
                    .is_ok()
                {
                    found = Some(id);
                    break;
                }
                ancestor = cx.world().parent_id(id);
            }
            found
        } else {
            return Ok(self.scroll);
        };
        if named == self.scroll.map(|scroll| scroll.stable_id()) {
            return Ok(self.scroll);
        }
        if let Some(old) = self.scroll.take() {
            nana_ui_runtime::__framework::cx_unobserve(cx, old.stable_id(), self.list.stable_id());
        }
        let Some(id) = named else {
            return Ok(None);
        };
        let scroll = Entity::<ScrollView>::from_stable_id(id);
        let moved = self.moved;
        cx.observe(scroll, self.list, move |_, _: &ScrollChanged, _| {
            moved.update(|at| *at += 1)
        })?;
        cx.observe(scroll, self.list, move |_, _: &ScrollViewportChanged, _| {
            moved.update(|at| *at += 1)
        })?;
        cx.observe(scroll, self.list, move |_, _: &ScrollLaidOut, _| {
            moved.update(|at| *at += 1)
        })?;
        self.scroll = Some(scroll);
        Ok(self.scroll)
    }

    /// How many columns the items flow into: 1 for a list; a grid's as many
    /// as its width fits, `None` while it has no width yet.
    fn units_columns(&self, cx: &AppContext) -> Option<usize> {
        let Some(grid) = self.grid else {
            return Some(1);
        };
        let width = world_component_layout_box(cx.world(), self.list.stable_id())
            .map_or(0.0, |bounds| bounds.width);
        (width > 0.0).then(|| grid_columns(width, grid))
    }

    /// Group the items into what the list places: each item, or grid rows
    /// of `columns`. `None` while a grid has no width yet.
    fn units(
        &self,
        columns: Option<usize>,
        items: &[(K, T)],
    ) -> Option<Vec<(Unit<K>, Range<usize>)>> {
        if self.grid.is_none() {
            return Some(
                items
                    .iter()
                    .enumerate()
                    .map(|(at, (key, _))| (Unit::Item(key.clone()), at..at + 1))
                    .collect(),
            );
        }
        let columns = columns?;
        Some(
            (0..items.len())
                .step_by(columns)
                .map(|start| {
                    let end = (start + columns).min(items.len());
                    let keys = items[start..end]
                        .iter()
                        .map(|(key, _)| key.clone())
                        .collect();
                    (Unit::Row { columns, keys }, start..end)
                })
                .collect(),
        )
    }

    fn sync(&mut self, cx: &mut AppContext, items: Keyed<K, T>) -> Result<(), FrameworkError> {
        if let (Some(grid), Some(theme)) = (&mut self.grid, self.theme)
            && let Some(step) = grid.gap_theme
        {
            let gap = theme.get().spacing.resolve(step).max(0.0);
            if gap != grid.gap {
                let difference = gap - grid.gap;
                grid.gap = gap;
                self.geometry.layout = VirtualListLayout::new(
                    (0..self.geometry.units.units.len())
                        .map(|at| (self.geometry.layout.extent(at..at + 1) + difference).max(1.0))
                        .collect::<Vec<_>>(),
                );
                self.version += 1;
            }
        } else if self.grid.is_none()
            && let (Some(step), Some(theme)) = (self.row_gap_theme, self.theme)
        {
            let gap = theme.get().spacing.resolve(step).max(0.0);
            if gap != self.row_gap {
                let difference = gap - self.row_gap;
                self.row_gap = gap;
                self.geometry.layout = VirtualListLayout::new(
                    (0..self.geometry.units.units.len())
                        .map(|at| (self.geometry.layout.extent(at..at + 1) + difference).max(1.0))
                        .collect::<Vec<_>>(),
                );
                self.version += 1;
            }
        }
        let Some(scroll) = self.scroll(cx)? else {
            // Unmount already-mounted items if the surrounding scroll area
            // detached so removed store keys cannot keep stale row watchers.
            if !self.state.mounted_keys().is_empty() || !self.geometry.units.units.is_empty() {
                self.geometry = Geometry::default();
                self.synced = None;
                self.version += 1;
                crate::VirtualList::sync_in_viewport(
                    cx,
                    self.list,
                    &mut self.state,
                    &self.geometry.layout,
                    crate::virtual_list::VirtualViewport::vertical(0.0, 0.0, 0.0),
                    self.version,
                    &[],
                    |_| unreachable!(),
                    |_| None,
                    |_, _| unreachable!(),
                    |_, _, _, _| Ok(()),
                )?;
                self.publish_geometry(None);
            }
            return Ok(());
        };
        let viewport = crate::VirtualList::viewport(cx, scroll, self.list, 0.0)?;
        let follow_end = cx.read(scroll, |view| view.follow_end)?;
        let mut request = self.with_shared(|shared| shared.request.take());
        let columns = self.units_columns(cx);
        let effective_columns = columns.or_else(|| {
            (!self.geometry.units.units.is_empty()).then_some(self.geometry.units.columns.max(1))
        });
        let regroup = self.synced != Some(items.stamp)
            || columns.is_some_and(|columns| columns != self.geometry.units.columns);
        // A grid with no width yet groups nothing and stays unsynced, so its
        // first width regroups even when that fits the one column units
        // start at. If items are already mounted when width temporarily hits
        // zero, keep regrouping with the previous column count so removals
        // still unmount stale rows immediately.
        let units = regroup
            .then(|| self.units(effective_columns, &items.items))
            .flatten();
        let focus = columns
            .is_some_and(|columns| columns != self.geometry.units.columns)
            .then(|| self.grid_focus(cx))
            .flatten();
        let geometry = &mut self.geometry;
        geometry.offset = viewport.offset[1];
        geometry.extent = viewport.extent[1];
        // A scroll keeps the items and the columns: nothing to regroup.
        if let Some(units) = units {
            let kept = &geometry.units;
            if units.len() != kept.units.len()
                || units
                    .iter()
                    .zip(&kept.units)
                    .any(|((unit, _), kept)| unit != kept)
            {
                // Items inserted or removed above the one at the top of the
                // viewport keep it where it is (scroll anchoring), unless the
                // list follows its end. Only while the viewport's top is
                // inside the list: a list starting at or below it (one card
                // of many in a page) has nothing above the viewport to keep
                // still. And not for a reorder of the same items: the
                // viewport stays where it is, rather than following the item
                // at its top to wherever that item was moved. (The same items
                // in the same order regroup into another column count: that
                // still keeps the reading position.)
                let reordered = items.items.len() == kept.keys.len()
                    && items
                        .items
                        .iter()
                        .all(|(key, _)| kept.positions.contains_key(key))
                    && items.items.iter().map(|(key, _)| key).ne(kept.keys.iter());
                if request.is_none()
                    && !follow_end
                    && !kept.units.is_empty()
                    && viewport.offset[1] > 0.0
                    && !reordered
                {
                    request = geometry
                        .first_visible(viewport.offset[1])
                        .map(|(key, inset)| Request::Keep(key, inset));
                }
                // Units that stay keep the extent they were placed or
                // measured at.
                let gap = self.grid.map_or(self.row_gap, |grid| grid.gap);
                let estimate = |members: &Range<usize>| {
                    let own = self.row_estimate.as_ref().and_then(|estimate| {
                        items.items[members.clone()]
                            .iter()
                            .map(|(_, item)| estimate(item))
                            .filter(|height| height.is_finite())
                            .reduce(f32::max)
                    });
                    own.map_or(self.row_height, |height| height.max(1.0)) + gap
                };
                let extents = units
                    .iter()
                    .map(|(unit, members)| {
                        kept.index.get(unit).map_or_else(
                            || estimate(members),
                            |&at| geometry.layout.extent(at..at + 1),
                        )
                    })
                    .collect::<Vec<_>>();
                geometry.layout = VirtualListLayout::new(extents);
                let index = units
                    .iter()
                    .enumerate()
                    .map(|(at, (unit, _))| (unit.clone(), at))
                    .collect();
                let (units, members) = units.into_iter().unzip();
                let keys: Vec<K> = items.items.iter().map(|(key, _)| key.clone()).collect();
                let positions = keys
                    .iter()
                    .enumerate()
                    .map(|(at, key)| (key.clone(), at))
                    .collect();
                geometry.units = Units {
                    units,
                    members,
                    index,
                    keys,
                    positions,
                    columns: effective_columns.unwrap_or(kept.columns),
                    grid: self.grid.is_some(),
                };
                self.version += 1;
            }
            self.synced = columns.is_some().then_some(items.stamp);
        }
        if let Some(focus) = &focus
            && geometry.unit_of(&focus.key).is_some()
            && matches!(request, None | Some(Request::Keep(..)))
        {
            request = Some(Request::Reveal(
                focus.key.clone(),
                VirtualAlignment::Nearest,
            ));
        }
        let retained = focus
            .as_ref()
            .and_then(|focus| geometry.unit_of(&focus.key))
            .map(|at| vec![geometry.units.units[at].clone()])
            .unwrap_or_default();
        let target = request
            .as_ref()
            .and_then(|request| geometry.target(request));
        let units = &geometry.units;
        let (row_fn, scope, grid, row_gap, row_gap_theme) = (
            &self.row_fn,
            self.scope,
            self.grid,
            self.row_gap,
            self.row_gap_theme,
        );
        let columns = units.columns;
        let key_at = |at: usize| units.units[at].clone();
        let index_of = |unit: &Unit<K>| units.index.get(unit).copied();
        let slot = |_: usize, _: &Unit<K>| match grid {
            // The gap below a grid row is part of its extent.
            Some(grid) => Stack::column(0.0).with_layout(|layout| {
                layout.padding_bottom = Some(LengthSpec::Px(grid.gap));
                if let Some(step) = grid.gap_theme {
                    layout.theme.padding_bottom =
                        Some(nana_ui_core::ThemeToken::Space(step).into());
                }
            }),
            None if row_gap > 0.0 || row_gap_theme.is_some() => {
                Stack::column(0.0).with_layout(|layout| {
                    layout.padding_bottom = Some(LengthSpec::Px(row_gap));
                    if let Some(step) = row_gap_theme {
                        layout.theme.padding_bottom =
                            Some(nana_ui_core::ThemeToken::Space(step).into());
                    }
                })
            }
            None => Stack::column(0.0),
        };
        let items = &items.items;
        let mount = |cx: &mut AppContext, slot: Entity<Stack>, at: usize, _: &Unit<K>| {
            let range = units.members[at].clone();
            mount_row(cx, slot, scope, || match grid {
                None => row_fn(items[range.start].1.clone()).into_any(),
                Some(grid) => grid_row(grid, columns, &items[range], row_fn),
            })
        };
        let placed = if self.measured {
            let (_, offset) = crate::VirtualList::sync_measured_at(
                cx,
                scroll,
                self.list,
                &mut self.state,
                &mut geometry.layout,
                self.overscan,
                target,
                self.version,
                &retained,
                key_at,
                index_of,
                slot,
                mount,
            )?;
            target.map(|_| offset)
        } else {
            crate::VirtualList::sync_retained_at(
                cx,
                scroll,
                self.list,
                &mut self.state,
                &geometry.layout,
                self.overscan,
                target,
                self.version,
                &retained,
                key_at,
                index_of,
                slot,
                mount,
            )?;
            target
        };
        if let Some(offset) = placed {
            self.scroll_list_to(cx, scroll, offset)?;
            self.geometry.offset = offset;
        }
        let target_cols = self.geometry.units.columns.max(1);
        if cx
            .read(self.list, |list| list.grid_columns != target_cols)
            .unwrap_or(false)
        {
            cx.update_component(self.list, |list, _| list.grid_columns = target_cols)?;
        }
        let (rows, item_keys) = self.built_rows(cx);
        self.geometry.rows = rows;
        self.geometry.item_keys = item_keys;
        if let Some(focus) = focus {
            self.restore_grid_focus(cx, focus)?;
        }
        if let Some(Request::RevealFocus(ref key, _)) = request
            && let Some(slot_or_cell) = self.geometry.rows.get(key).copied()
            && let Some(target_focus) = first_focusable_in(cx, slot_or_cell)
            && let Some(document) = cx.world().document_of(target_focus)
            && cx.world().focused(document) != Some(target_focus)
        {
            cx.focus_node_in_place(document, target_focus)?;
        }
        // Rows revealed at their estimate are measured after the next
        // layout, which moves an item aligned to the end or the center:
        // reveal it again then, until nothing it shows is estimated.
        let again = match request {
            Some(ref request @ (Request::Reveal(..) | Request::RevealFocus(..)))
                if self.state.pending_measure() =>
            {
                match request {
                    Request::Reveal(k, a) => Some(Request::Reveal(k.clone(), *a)),
                    Request::RevealFocus(k, a) => Some(Request::RevealFocus(k.clone(), *a)),
                    _ => None,
                }
            }
            _ => None,
        };
        // Readers get copies of the units and the layout made only when they
        // changed: a scroll that measures nothing copies neither.
        self.publish_geometry(again);
        if self.within.is_some() || self.within_nearest || self.grid.is_some() || self.measured {
            // Content above the list, the list's own width, or the height a
            // measured row lays out at -- rows mounted now, or a row whose
            // content grew -- can change with no scroll or viewport change:
            // look again after the next layout pass (one only happens when
            // something changed).
            nana_ui_runtime::__framework::cx_notify_laid_out(cx, scroll);
        }
        Ok(())
    }

    fn publish_geometry(&mut self, request: Option<Request<K>>) {
        let units = (self.published.0 != self.version).then(|| self.geometry.units.clone());
        let measurements = self.state.measurements();
        let layout = (units.is_some() || self.published.1 != measurements)
            .then(|| self.geometry.layout.clone());
        self.published = (self.version, measurements);
        let geometry = &self.geometry;
        self.with_shared(|shared| {
            let published = &mut shared.published;
            if let Some(units) = units {
                published.units = units;
            }
            if let Some(layout) = layout {
                published.layout = layout;
            }
            published.offset = geometry.offset;
            published.extent = geometry.extent;
            published.rows.clone_from(&geometry.rows);
            published.item_keys.clone_from(&geometry.item_keys);
            if shared.request.is_none() {
                shared.request = request;
            }
        });
    }

    fn with_shared<R>(&self, f: impl FnOnce(&mut Shared<K>) -> R) -> R {
        f(&mut self.shared.lock().unwrap_or_else(PoisonError::into_inner))
    }

    fn grid_focus(&self, cx: &AppContext) -> Option<GridFocus<K>> {
        let document = cx.world().node(self.list.stable_id())?.document;
        let mut node = cx.world().focused(document)?;
        let mut path = Vec::new();
        loop {
            if let Some((key, _)) = self.geometry.rows.iter().find(|(_, cell)| **cell == node) {
                path.reverse();
                return Some(GridFocus {
                    key: key.clone(),
                    path,
                });
            }
            let child = cx.world().node(node)?;
            let parent = child.parent?;
            let siblings = cx.world().node(parent)?.children;
            let index = siblings.iter().position(|id| *id == node)?;
            let key = cx.assembly_key(parent, node).map(str::to_owned);
            path.push((index, key, child.kind));
            node = parent;
            if node == self.list.stable_id() {
                return None;
            }
        }
    }

    fn restore_grid_focus(
        &self,
        cx: &mut AppContext,
        focus: GridFocus<K>,
    ) -> Result<(), FrameworkError> {
        let Some(mut node) = self.geometry.rows.get(&focus.key).copied() else {
            return Ok(());
        };
        let document = cx
            .world()
            .node(node)
            .ok_or(FrameworkError::MissingView(node))?
            .document;
        // A focus listener may have intentionally moved focus while old rows
        // were removed. Such a request takes precedence over restoration.
        if cx.world().focused(document).is_some() {
            return Ok(());
        }
        for (index, key, kind) in focus.path {
            let Some(parent) = cx.world().node(node) else {
                return Ok(());
            };
            let child = match key {
                Some(key) => parent
                    .children
                    .into_iter()
                    .find(|child| cx.assembly_key(node, *child) == Some(key.as_str())),
                None => parent.children.get(index).copied(),
            };
            let Some(child) = child.filter(|child| {
                cx.world()
                    .node(*child)
                    .is_some_and(|node| node.kind == kind)
            }) else {
                return Ok(());
            };
            node = child;
        }
        cx.focus_node_in_place(document, node)?;
        Ok(())
    }

    /// Scroll so the viewport's top is `offset` into the list: now, as far
    /// as the ScrollView's extent allows, and exactly once the next layout
    /// gives it the list's new extent (a data change the list has not been
    /// laid out with yet), wherever the list then sits in the content.
    fn scroll_list_to(
        &self,
        cx: &mut AppContext,
        scroll: Entity<ScrollView>,
        offset: f32,
    ) -> Result<(), FrameworkError> {
        let start = match (
            nana_ui_runtime::__framework::world_component_layout_box(
                cx.world(),
                self.list.stable_id(),
            ),
            nana_ui_runtime::__framework::world_component_layout_box(
                cx.world(),
                scroll.stable_id(),
            ),
        ) {
            (Some(list), Some(scroll)) => list.y - scroll.y,
            _ => 0.0,
        };
        let current = cx
            .world()
            .scroll_offset(scroll.stable_id())
            .unwrap_or_default();
        cx.scroll_to(
            scroll,
            ScrollOffset {
                x: current.x,
                y: start + offset,
            },
        )?;
        cx.restore_scroll_anchor(
            scroll,
            ScrollAnchor {
                row: self.list.stable_id(),
                viewport_y: -offset,
            },
        )
    }

    /// The node each built item's view is in: its row's slot, or in a grid
    /// its cell of the row, plus the reverse map from the slot/cell and its
    /// mounted descendants back to `K`.
    fn built_rows(&self, cx: &AppContext) -> (HashMap<K, StableNodeId>, HashMap<StableNodeId, K>) {
        let geometry = &self.geometry.units;
        let mut rows = HashMap::new();
        let mut item_keys = HashMap::new();
        let record = |rows: &mut HashMap<K, StableNodeId>,
                      item_keys: &mut HashMap<StableNodeId, K>,
                      key: K,
                      slot_or_cell: StableNodeId| {
            rows.insert(key.clone(), slot_or_cell);
            let mut stack = vec![slot_or_cell];
            while let Some(id) = stack.pop() {
                item_keys.insert(id, key.clone());
                if let Some(node) = cx.world().node(id) {
                    stack.extend(node.children.iter().copied());
                }
            }
        };
        for unit in self.state.mounted_keys() {
            let (Some(slot), Some(&at)) = (self.state.entity(unit), geometry.index.get(unit))
            else {
                continue;
            };
            let members = geometry.members[at].clone();
            if self.grid.is_none() {
                if let Some(key) = geometry.keys.get(members.start) {
                    record(&mut rows, &mut item_keys, key.clone(), slot.stable_id());
                }
                continue;
            }
            // A grid row's slot holds the row, which holds a cell per column.
            let cells = cx
                .world()
                .node(slot.stable_id())
                .and_then(|slot| slot.children.first().copied())
                .and_then(|row| cx.world().node(row))
                .map(|row| row.children.to_vec())
                .unwrap_or_default();
            for (position, cell) in members.zip(cells) {
                if let Some(key) = geometry.keys.get(position) {
                    record(&mut rows, &mut item_keys, key.clone(), cell);
                }
            }
        }
        (rows, item_keys)
    }
}

fn first_focusable_in(cx: &AppContext, root: StableNodeId) -> Option<StableNodeId> {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if cx
            .world()
            .interaction(id)
            .is_some_and(|interaction| interaction.focusable)
            && !cx
                .world()
                .accessibility(id)
                .is_some_and(|state| state.disabled || state.display_only)
        {
            return Some(id);
        }
        if let Some(node) = cx.world().node(id) {
            stack.extend(node.children.iter().rev().copied());
        }
    }
    None
}

fn grid_columns(width: f32, grid: Grid) -> usize {
    (((width + grid.gap) / (grid.min_width + grid.gap)).floor() as usize).max(1)
}

/// One grid row: each item in an equal share of the width. A short last
/// row leaves the shares after it empty, so its columns line up.
fn grid_row<T: Clone, K, V: IntoView>(
    grid: Grid,
    columns: usize,
    items: &[(K, T)],
    row_fn: &impl Fn(T) -> V,
) -> AnyView {
    let share = || {
        Stack::column(0.0).with_layout(|layout| {
            layout.width = Some(LengthSpec::Px(0.0));
            layout.min_width = Some(LengthSpec::Px(0.0));
            layout.flex_basis = Some(LengthSpec::Px(0.0));
            layout.flex_grow = Some(1.0);
            layout.flex_shrink = Some(1.0);
        })
    };
    let mut cells = items
        .iter()
        .map(|(_, item)| {
            widget(share())
                .children(row_fn(item.clone()).into_any())
                .into_any()
        })
        .collect::<Vec<_>>();
    cells.extend((items.len()..columns).map(|_| widget(share()).into_any()));
    widget(
        Stack::fill_row(grid.gap)
            .align(AlignSpec::Start)
            .with_layout(|layout| {
                if let Some(step) = grid.gap_theme {
                    layout.theme.gap = Some(nana_ui_core::ThemeToken::Space(step).into());
                }
            }),
    )
    .children(cells)
    .into_any()
}

/// Build one row's view into its placement slot, in a scope the row's roots
/// own: despawning the slot disposes it. The slot is the row's key scope:
/// what the row keys is found from it, and rows keying the same names do
/// not meet.
fn mount_row<V: IntoView>(
    cx: &mut AppContext,
    slot: Entity<Stack>,
    scope: Option<ScopeKey>,
    row: impl FnOnce() -> V,
) -> Result<(), FrameworkError> {
    build_under(cx, slot, |vb, created| {
        let built = build_scoped(vb, scope, || row().into_any());
        created.push(built.scope);
    })
}

impl<T, K, S, KF, RF, V> IntoView for EachVirtual<T, K, S, KF, RF>
where
    T: Clone + Send + 'static,
    K: Eq + Hash + Clone + Send + 'static,
    S: Readable<Vec<T>>,
    KF: Fn(&T) -> K + Send + 'static,
    RF: Fn(T) -> V + Send + 'static,
    V: IntoView,
{
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let moved = nana_ui_runtime::view::signal(0u64);
        let bump = move || moved.update(|at| *at += 1);
        // The list takes the width it is given, not its rows': rows wrap
        // their text to it and grid columns divide it.
        let mut list = List::new().multiselectable(self.multiselectable);
        std::sync::Arc::make_mut(&mut list.style.layout).width = Some(LengthSpec::Percent(100.0));
        let (scroll, list, within, within_nearest) = match self.container {
            Container::Own(scroll) => {
                let Some(scroll) = container(*scroll, self.key, self.style, self.site).place(vb)
                else {
                    return;
                };
                let list = vb.ui.nest(scroll, |ui| ui.child("list", list));
                vb.ui.on(scroll, move |_, _: &ScrollChanged, _| bump());
                vb.ui
                    .on(scroll, move |_, _: &ScrollViewportChanged, _| bump());
                if self.measured || self.grid.is_some() {
                    vb.ui.on(scroll, move |_, _: &ScrollLaidOut, _| bump());
                }
                (Some(scroll), list, None, false)
            }
            Container::Within(within) => {
                let Some(list) = container(list, self.key, self.style, self.site).place(vb) else {
                    return;
                };
                (None, list, Some(within), false)
            }
            Container::WithinNearest => {
                let Some(list) = container(list, self.key, self.style, self.site).place(vb) else {
                    return;
                };
                let ctx_ref =
                    nana_ui_runtime::view::nearest_scroll_context().map(|ctx| ctx.node_ref());
                (None, list, ctx_ref, ctx_ref.is_none())
            }
        };
        let id = list.stable_id();
        if id == UNBUILT {
            return;
        }
        let shared = match self.list_ref {
            Some(list_ref) => list_ref.shared,
            None => Arc::new(Mutex::new(Shared::default())),
        };
        {
            // A handle given to a list built again answers for the new one.
            let mut shared = shared.lock().unwrap_or_else(PoisonError::into_inner);
            *shared = Shared::default();
            shared.wake = Some(moved);
        }
        if let Some(mut on_select) = self.on_select {
            let shared_for_select = Arc::clone(&shared);
            vb.ui.on(list, move |_, event: &ListSelectionRequested, _| {
                let key = {
                    let shared = shared_for_select
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner);
                    shared
                        .published
                        .item_keys
                        .get(&event.item)
                        .cloned()
                        .or_else(|| {
                            (event.gesture == SelectionGesture::SelectAll)
                                .then(|| shared.published.units.keys.first().cloned())
                                .flatten()
                        })
                };
                if let Some(key) = key {
                    let request = VirtualSelectionRequest {
                        key,
                        gesture: event.gesture,
                        step: event.step,
                    };
                    on_select(&request);
                }
            });
        }
        let (items, key_fn) = (self.items, self.key_fn);
        let stamps = Cell::new(0u64);
        let items = nana_ui_runtime::view::computed(move || {
            stamps.set(stamps.get() + 1);
            items.with_value(|items| keyed(stamps.get(), items, &key_fn))
        });
        let effect =
            reactive::create_effect(vb.st.tag, EffectTarget::Structural(id), None, self.site);
        let binding = EachVirtualBinding {
            items,
            synced: None,
            row_fn: self.row_fn,
            scope: reactive::current_scope(),
            moved,
            within,
            within_nearest,
            scroll,
            list,
            grid: self.grid,
            row_gap: self.row_gap,
            row_gap_theme: self.row_gap_theme,
            theme: (self.measured
                || self.grid.is_some_and(|grid| grid.gap_theme.is_some())
                || self.row_gap_theme.is_some())
            .then(|| {
                let theme = nana_ui_runtime::view::theme_signal();
                nana_ui_runtime::view::computed(move || {
                    theme.with(|theme| ThemeGeometry::read(theme))
                })
            }),
            state: if self.measured {
                VirtualListItems::measured()
            } else {
                VirtualListItems::default()
            },
            geometry: Geometry::default(),
            shared,
            row_height: self.row_height,
            row_estimate: self.row_estimate,
            measured: self.measured,
            overscan: self.overscan,
            version: 0,
            published: (u64::MAX, u64::MAX),
        };
        // Subscribe now; the first window follows the first layout, whose
        // viewport event moves it. An ancestor's events are only heard once
        // a sync has found it, so ask for that first sync.
        let within_ancestor = binding.within.is_some() || binding.within_nearest;
        reactive::run_tracked(effect, || binding.read());
        vb.st.parts.structural.push((id, effect, Box::new(binding)));
        if within_ancestor {
            bump();
        }
    }
}

impl<T, K, RF, V> StructuralBinding for EachVirtualBinding<T, K, RF>
where
    T: Clone + Send + 'static,
    K: Eq + Hash + Clone + Send + 'static,
    RF: Fn(T) -> V + Send + 'static,
    V: IntoView,
{
    fn update(
        &mut self,
        cx: &mut AppContext,
        _container: StableNodeId,
        effect: EffectKey,
    ) -> Result<(), FrameworkError> {
        let items = reactive::run_tracked(effect, || self.read());
        self.sync(cx, items)
    }
}

#[cfg(test)]
mod tests {
    use super::Unit;

    #[test]
    fn grid_row_identity_keeps_structure_without_hash_collisions() {
        let same_keys_different_columns = Unit::Row {
            columns: 2,
            keys: vec![1_u32, 2],
        };
        let different_keys = Unit::Row {
            columns: 2,
            keys: vec![3_u32, 4],
        };
        let different_columns = Unit::Row {
            columns: 3,
            keys: vec![1_u32, 2],
        };

        assert!(same_keys_different_columns != different_keys);
        assert!(same_keys_different_columns != different_columns);
    }
}
