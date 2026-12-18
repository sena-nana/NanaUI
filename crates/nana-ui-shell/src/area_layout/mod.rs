//! Area layout (#340): the window cut into rectangles that never overlap, the
//! way 3D and animation tools lay out their editors. Each area shows one
//! editor the application chooses, under a header the application fills.
//!
//! - The dividers between areas drag; each side keeps at least
//!   [`AreaLayout::min_size`] px.
//! - Dragging from an area's top corner into the area splits it there: mostly
//!   sideways cuts it side by side, mostly down cuts it top and bottom. Dragging
//!   into the area beside it, when the two are the halves of one split, joins
//!   them: the area dragged from takes the other's place. A preview shows the
//!   cut line or the area that goes.
//! - An area can be maximized over the whole layout and restored.
//! - The layout ([`AreaLayoutModel`]) is plain data that serializes with each
//!   area's editor type id and state key; switching between saved layouts
//!   (workspaces) only moves the contents, so their state survives.
//!
//! Contents come from the view: a child keyed with an area's id is its
//! content, one keyed `{id}:header` its header. A child keyed
//! `editor:{type}` (and `editor:{type}:header`) is an editor's content and
//! goes to an area showing that editor, so areas split off or switched to
//! another editor show it (#351). Keyed children whose area is not in the
//! layout wait, hidden, until a layout shows it again.
//!
//! With [`AreaLayout::editor_select`] every header starts with a select of
//! editor types; choosing one is [`AreaLayout::set_editor`].

mod model;

use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, CursorSpec, DisplaySpec, FlexDirection, LengthSpec, OverflowSpec, PositionSpec,
    SemanticColorRole,
};

pub use model::{
    Area, AreaAxis, AreaGeometry, AreaLayoutError, AreaLayoutModel, AreaNode, AreaSplitter,
};

use nana_ui_runtime::__framework::hooks::TypeBehavior;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::__framework::{
    cx_assembled_children, cx_assembled_slot, cx_commit_mutations, cx_set_assembled_slot,
    world_component_layout_box, world_framework_strings, world_node_theme,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, DocumentId, Entity,
    FrameworkError, InteractionState, LayoutBox, MutationQueue, NodeKind, NodePointer,
    NodePointerHooks, NodeStyle, NodeWheel, Select, SelectChanged, SelectOption,
    SelectionOrientation, StableNodeId, UiWorld, View,
};

fn append_children(
    cx: &mut AppContext,
    parent: StableNodeId,
    children: &[StableNodeId],
) -> Result<(), FrameworkError> {
    if children.is_empty() {
        return Ok(());
    }
    let mut mutations = MutationQueue::new();
    for &child in children {
        mutations.insert(parent, child, None);
    }
    cx_commit_mutations(cx, mutations)?;
    Ok(())
}

/// The key prefix of a content placed by its editor type (#351).
const EDITOR_KEY: &str = "editor:";

/// The key of `editor`'s content.
fn editor_key(editor: &str) -> String {
    format!("{EDITOR_KEY}{editor}")
}

/// A corner drag moves this far before it means anything, px.
const DRAG_SLOP: f32 = nana_ui_core::space::SM;
/// The square at an area's top corners a split or join starts from, px.
const CORNER: f32 = nana_ui_core::space::XL;
/// The cut line a split previews, px.
const PREVIEW_LINE: f32 = nana_ui_core::space::XXS;
/// The least a divider grabs, however thin the gap it draws, px.
const GRIP: f32 = nana_ui_core::space::SM;

/// What changed in the layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AreaChange {
    /// A divider moved.
    Resized,
    /// `area` was cut; `new` is the other half, showing the same editor.
    Split { area: String, new: String },
    /// `removed` went; `kept` took its place.
    Joined { kept: String, removed: String },
    /// The maximized area, `None` when everything shows again.
    Maximized(Option<String>),
    /// `area` shows another editor.
    Editor { area: String },
    /// `area` was collapsed or expanded.
    Collapsed { area: String, collapsed: bool },
    /// The application set a whole new layout.
    Replaced,
}

/// Which interactive or programmatic layout operations an [`AreaLayout`]
/// permits. All are enabled by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaCapabilities {
    pub split: bool,
    pub join: bool,
    pub resize: bool,
    pub maximize: bool,
}

impl Default for AreaCapabilities {
    fn default() -> Self {
        Self::all()
    }
}

impl AreaCapabilities {
    pub const fn all() -> Self {
        Self {
            split: true,
            join: true,
            resize: true,
            maximize: true,
        }
    }

    pub const fn none() -> Self {
        Self {
            split: false,
            join: false,
            resize: false,
            maximize: false,
        }
    }

    pub const fn split(mut self, split: bool) -> Self {
        self.split = split;
        self
    }

    pub const fn join(mut self, join: bool) -> Self {
        self.join = join;
        self
    }

    pub const fn resize(mut self, resize: bool) -> Self {
        self.resize = resize;
        self
    }

    pub const fn maximize(mut self, maximize: bool) -> Self {
        self.maximize = maximize;
        self
    }
}

/// The layout changed; `model` is the new one, to keep or save.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaLayoutChanged {
    pub change: AreaChange,
    pub model: AreaLayoutModel,
}

/// A corner drag in progress.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CornerDrag {
    area: String,
    origin: (f32, f32),
    action: Option<CornerAction>,
}

/// What releasing a corner drag does.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CornerAction {
    Split { axis: AreaAxis, ratio: f32 },
    Join { remove: String },
}

/// The nodes built for one node of the tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AreaPart {
    Split {
        path: Vec<bool>,
        axis: AreaAxis,
        container: StableNodeId,
        bar: StableNodeId,
        first: StableNodeId,
        second: StableNodeId,
    },
    Area {
        id: String,
        frame: StableNodeId,
        header: StableNodeId,
        content: StableNodeId,
        corners: [StableNodeId; 2],
        /// The editor type select at the start of the header.
        select: Option<StableNodeId>,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AreaParts {
    /// The tree the nodes were built for, ratios aside.
    shape: AreaNode,
    pub(crate) top: StableNodeId,
    pub(crate) nodes: Vec<AreaPart>,
    pub(crate) preview: StableNodeId,
    /// Where keyed contents whose area is not shown wait.
    pub(crate) stash: StableNodeId,
}

/// Areas cut from one rectangle; see the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct AreaLayout {
    pub model: AreaLayoutModel,
    /// Space between areas, the dividers' grab width, px.
    pub gap: f32,
    /// The least either side of a divider keeps, px.
    pub min_size: f32,
    pub style: NodeStyle,
    /// How every area's frame and header are painted.
    pub chrome: AreaChrome,
    /// Which layout mutations are permitted; all enabled by default.
    pub capabilities: AreaCapabilities,
    /// What assistive technology calls an area, by its editor type id, in the
    /// interface's language (#350). An editor without one is called by its id.
    /// Not part of [`AreaLayoutModel`], which stays language-free data.
    pub labels: std::collections::BTreeMap<String, Arc<str>>,
    /// The editor type select at the start of every header (#351); `None`
    /// leaves the headers to the application.
    pub editor_select: Option<AreaEditorSelect>,
    /// The area each editor type was last chosen in: its `editor:` content
    /// goes there.
    pub(crate) hosts: std::collections::BTreeMap<String, String>,
    pub(crate) drag: Option<CornerDrag>,
}

/// How every area is painted. The default is the tiled look: small corners and
/// a header filled apart from the content. A larger corner tier, a header in
/// the frame's own fill and a hairline under it make each area read as a
/// separate panel when the layout's [`AreaLayout::gap`] shows the background
/// between them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AreaChrome {
    /// The corner tier of each area's frame.
    pub frame_radius: nana_ui_core::RadiusTier,
    /// The fill of each area's header; the frame itself is the surface.
    pub header_background: SemanticColorRole,
    /// A hairline between the header and the content.
    pub header_divider: bool,
    /// The header's height in logical pixels, its content centred in it.
    /// `None` is the small control height: one row of compact controls and
    /// nothing around them. A taller header leaves room for controls grouped
    /// on a track, or a band that reads as the area's title bar.
    pub header_height: Option<f32>,
    /// Collapsed width in logical pixels when an area collapses along a
    /// horizontal split. `None` defaults to the effective header height.
    pub collapsed_width: Option<f32>,
}

impl Default for AreaChrome {
    fn default() -> Self {
        Self {
            frame_radius: nana_ui_core::RadiusTier::Sm,
            header_background: SemanticColorRole::Subtle,
            header_divider: false,
            header_height: None,
            collapsed_width: None,
        }
    }
}

fn effective_header_height(chrome: AreaChrome, default_height: f32) -> f32 {
    chrome
        .header_height
        .filter(|height| height.is_finite() && *height > 0.0)
        .unwrap_or(default_height)
}

fn effective_collapsed_width(chrome: AreaChrome, default_height: f32) -> f32 {
    chrome
        .collapsed_width
        .filter(|width| width.is_finite() && *width > 0.0)
        .unwrap_or_else(|| effective_header_height(chrome, default_height))
}

/// The editor types an area's header select offers, in order, named by
/// [`AreaLayout::labels`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AreaEditorSelect {
    pub editors: Vec<String>,
    /// What assistive technology calls the select; `None` is the framework
    /// strings' `area_layout.editor_type`.
    pub label: Option<Arc<str>>,
}

impl AreaEditorSelect {
    pub fn new<E: Into<String>>(editors: impl IntoIterator<Item = E>) -> Self {
        Self {
            editors: editors.into_iter().map(Into::into).collect(),
            label: None,
        }
    }

    /// See [`Self::label`]; an empty name is none.
    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        let label = label.into();
        self.label = (!label.is_empty()).then_some(label);
        self
    }
}

impl AreaLayout {
    pub fn new(mut model: AreaLayoutModel) -> Self {
        model.fold_past_split_depth();
        Self {
            model,
            gap: nana_ui_core::space::XXS,
            min_size: 48.0,
            style: layout_style(),
            chrome: AreaChrome::default(),
            capabilities: AreaCapabilities::default(),
            labels: Default::default(),
            editor_select: None,
            hosts: Default::default(),
            drag: None,
        }
    }

    /// Start every area's header with a select of `select`'s editor types;
    /// choosing one shows it in that area ([`AppContext::set_area_editor`]).
    /// [`AppContext::set_area_editor_select`] changes it later.
    pub fn editor_select(mut self, select: AreaEditorSelect) -> Self {
        self.editor_select = Some(select);
        self
    }

    /// Name the areas showing each editor, `(editor type id, label)`; see
    /// [`Self::labels`]. [`AppContext::set_area_labels`] changes them later.
    pub fn labels<E: Into<String>, L: Into<Arc<str>>>(
        mut self,
        labels: impl IntoIterator<Item = (E, L)>,
    ) -> Self {
        self.labels = labels
            .into_iter()
            .map(|(editor, label)| (editor.into(), label.into()))
            .collect();
        self
    }

    /// Replaces the node style wholesale.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(1.0);
        self
    }

    /// See [`AreaChrome`].
    pub fn chrome(mut self, chrome: AreaChrome) -> Self {
        self.chrome = chrome;
        self
    }

    pub fn min_size(mut self, min_size: f32) -> Self {
        self.min_size = min_size.max(0.0);
        self
    }

    /// See [`AreaCapabilities`].
    pub fn capabilities(mut self, capabilities: AreaCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Permit or forbid splitting areas (both corner-drag and [`AppContext::split_area`]).
    pub fn allow_split(mut self, allow: bool) -> Self {
        self.capabilities.split = allow;
        self
    }

    /// Permit or forbid joining sibling areas (both corner-drag and [`AppContext::join_areas`]).
    pub fn allow_join(mut self, allow: bool) -> Self {
        self.capabilities.join = allow;
        self
    }

    /// Permit or forbid dragging dividers to resize areas.
    pub fn allow_resize(mut self, allow: bool) -> Self {
        self.capabilities.resize = allow;
        self
    }

    /// Permit or forbid maximizing an area ([`AppContext::toggle_area_maximized`]).
    pub fn allow_maximize(mut self, allow: bool) -> Self {
        self.capabilities.maximize = allow;
        self
    }
}

impl ComponentView for AreaLayout {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::AREA_LAYOUT.type_id);

    fn fit_framework_limits(&mut self) {
        self.model.fold_past_split_depth();
    }

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        assembler: Some(Self::assemble),
        slot_assembler: Some(Self::assemble),
        ..TypeBehavior::NONE
    };

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // the layout is the user's once they have dragged it; a view that
        // means to replace it calls `set_area_layout`
        next.model = std::mem::replace(&mut self.model, next.model);
        next.hosts = std::mem::take(&mut self.hosts);
        next.drag = if next.capabilities.split || next.capabilities.join {
            self.drag.take()
        } else {
            None
        };
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "area-layout".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState::default(),
        );
    }
}

/// A container, a frame, a slot or the preview: a styled box the layout keeps.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AreaBox {
    tag: &'static str,
    pub(crate) style: NodeStyle,
    accessibility: AccessibilityState,
}

impl AreaBox {
    fn new(tag: &'static str, style: NodeStyle) -> Self {
        Self {
            tag,
            style,
            accessibility: AccessibilityState::default(),
        }
    }
}

impl ComponentView for AreaBox {
    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: self.tag.into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            self.accessibility.clone(),
        );
    }
}

/// A divider: dragging it moves the split's ratio.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AreaBar {
    layout: StableNodeId,
    path: Vec<bool>,
    axis: AreaAxis,
    style: NodeStyle,
    dragging: bool,
    resizable: bool,
}

impl ComponentView for AreaBar {
    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        pointer: Some(&BAR_POINTER),
        ..TypeBehavior::NONE
    };

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "area-divider".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let mut style = self.style.clone();
        if self.dragging && self.resizable {
            style.set_background(Some(SemanticColorRole::Accent));
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: self.resizable,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Separator,
                orientation: Some(match self.axis {
                    AreaAxis::Horizontal => SelectionOrientation::Vertical,
                    AreaAxis::Vertical => SelectionOrientation::Horizontal,
                }),
                ..AccessibilityState::default()
            },
        );
    }
}

/// An area's top corner: a drag from it splits or joins.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AreaCorner {
    layout: StableNodeId,
    area: String,
    style: NodeStyle,
    active: bool,
}

impl ComponentView for AreaCorner {
    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        pointer: Some(&CORNER_POINTER),
        ..TypeBehavior::NONE
    };

    fn share_layouts(&mut self, share: &mut dyn FnMut(&mut Arc<nana_ui_core::LayoutStyle>)) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "area-corner".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: self.active,
                focusable: false,
            },
            AccessibilityState {
                hidden: true,
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SideSizing {
    Grow(f32),
    Collapsed(f32),
}

fn layout_style() -> NodeStyle {
    let mut style = NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.position = PositionSpec::Relative;
    layout.direction = Some(FlexDirection::Column);
    layout.width = Some(LengthSpec::Fill);
    layout.height = Some(LengthSpec::Fill);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.min_height = Some(LengthSpec::Px(0.0));
    style
}

/// A split's container, or a frame, as one side of its parent split.
fn side_style(mut style: NodeStyle, sizing: SideSizing, shown: bool) -> NodeStyle {
    let layout = Arc::make_mut(&mut style.layout);
    match sizing {
        SideSizing::Grow(grow) => {
            layout.flex_grow = Some(grow);
            layout.flex_shrink = Some(1.0);
            layout.flex_basis = Some(LengthSpec::Px(0.0));
        }
        SideSizing::Collapsed(extent) => {
            layout.flex_grow = Some(0.0);
            layout.flex_shrink = Some(1.0);
            layout.flex_basis = Some(LengthSpec::Px(extent.max(0.0)));
        }
    }
    layout.align_self = Some(AlignSpec::Stretch);
    layout.min_width = Some(LengthSpec::Px(0.0));
    layout.min_height = Some(LengthSpec::Px(0.0));
    layout.display = (!shown).then_some(DisplaySpec::None);
    style
}

fn container_style(axis: AreaAxis, sizing: SideSizing, shown: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    Arc::make_mut(&mut style.layout).direction = Some(match axis {
        AreaAxis::Horizontal => FlexDirection::Row,
        AreaAxis::Vertical => FlexDirection::Column,
    });
    side_style(style, sizing, shown)
}

fn bar_style(axis: AreaAxis, gap: f32, shown: bool, resizable: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        if resizable {
            // a thin seam still grabs GRIP px: the bar reaches over the areas'
            // edges by negative margins and stays above them
            let grip = gap.max(GRIP);
            let reach = Some(LengthSpec::Px(-(grip - gap) / 2.0));
            match axis {
                AreaAxis::Horizontal => {
                    layout.width = Some(LengthSpec::Px(grip));
                    layout.margin_left = reach;
                    layout.margin_right = reach;
                }
                AreaAxis::Vertical => {
                    layout.height = Some(LengthSpec::Px(grip));
                    layout.margin_top = reach;
                    layout.margin_bottom = reach;
                }
            }
            layout.cursor = Some(match axis {
                AreaAxis::Horizontal => CursorSpec::EwResize,
                AreaAxis::Vertical => CursorSpec::NsResize,
            });
            style.interaction.hovered.background = Some(SemanticColorRole::BorderStrong);
        } else {
            match axis {
                AreaAxis::Horizontal => layout.width = Some(LengthSpec::Px(gap)),
                AreaAxis::Vertical => layout.height = Some(LengthSpec::Px(gap)),
            }
        }
        layout.position = PositionSpec::Relative;
        layout.z_index = Some(1);
        layout.flex_shrink = Some(0.0);
        layout.align_self = Some(AlignSpec::Stretch);
        layout.display = (!shown).then_some(DisplaySpec::None);
    }
    style
}

fn frame_style(sizing: SideSizing, shown: bool, chrome: AreaChrome) -> NodeStyle {
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Relative;
        layout.direction = Some(FlexDirection::Column);
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
    }
    style.set_background(Some(SemanticColorRole::Surface));
    style.set_radius(Some(chrome.frame_radius));
    side_style(style, sizing, shown)
}

fn header_style(chrome: AreaChrome, horizontal_collapsed: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Row);
        layout.align_items = AlignSpec::Center;
        layout.gap = Some(LengthSpec::Px(nana_ui_core::space::XS));
        let pad_x = if horizontal_collapsed { 0.0 } else { CORNER };
        layout.padding_left = Some(LengthSpec::Px(pad_x));
        layout.padding_right = Some(LengthSpec::Px(pad_x));
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.flex_shrink = Some(0.0);
        layout.align_self = Some(AlignSpec::Stretch);
        if chrome.header_divider {
            // only the edge that meets the content
            layout.border_width = Some(0.0);
            layout.border_sides.bottom_width = Some(nana_ui_core::HAIRLINE);
            layout.theme.border_bottom_width =
                Some(nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into());
        }
    }
    style.set_background(Some(chrome.header_background));
    if chrome.header_divider {
        style.set_border(Some(SemanticColorRole::BorderSoft));
    }
    match chrome
        .header_height
        .filter(|height| height.is_finite() && *height > 0.0)
    {
        Some(height) => {
            let layout = Arc::make_mut(&mut style.layout);
            layout.height = Some(LengthSpec::Px(height));
            layout.min_height = Some(LengthSpec::Px(height));
        }
        None => {
            style.set_control_height(Some(nana_ui_core::ControlHeight::Exact(
                nana_ui_core::ControlSize::Small,
            )));
        }
    }
    style
}

fn content_style(shown: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Column);
        layout.flex_grow = Some(1.0);
        layout.flex_basis = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.align_self = Some(AlignSpec::Stretch);
        layout.overflow_x = OverflowSpec::Hidden;
        layout.overflow_y = OverflowSpec::Hidden;
        layout.display = (!shown).then_some(DisplaySpec::None);
    }
    style
}

fn corner_style(right: bool, active: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    {
        let layout = Arc::make_mut(&mut style.layout);
        layout.position = PositionSpec::Absolute;
        layout.offset_top = Some(LengthSpec::Px(0.0));
        if right {
            layout.offset_right = Some(LengthSpec::Px(0.0));
        } else {
            layout.offset_left = Some(LengthSpec::Px(0.0));
        }
        layout.width = Some(LengthSpec::Px(CORNER));
        layout.height = Some(LengthSpec::Px(CORNER));
        layout.z_index = Some(1);
        if active {
            layout.cursor = Some(CursorSpec::Crosshair);
        } else {
            layout.display = Some(DisplaySpec::None);
        }
    }
    if active {
        style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    }
    style
}

fn hidden_style() -> NodeStyle {
    let mut style = NodeStyle::default();
    Arc::make_mut(&mut style.layout).display = Some(DisplaySpec::None);
    style
}

/// The preview of a corner drag, `rect` in the layout's own px.
fn preview_style(rect: Option<LayoutBox>, join: bool) -> NodeStyle {
    let mut style = NodeStyle::default();
    let layout = Arc::make_mut(&mut style.layout);
    layout.position = PositionSpec::Absolute;
    layout.z_index = Some(2);
    match rect {
        Some(rect) => {
            layout.offset_left = Some(LengthSpec::Px(rect.x));
            layout.offset_top = Some(LengthSpec::Px(rect.y));
            layout.width = Some(LengthSpec::Px(rect.width));
            layout.height = Some(LengthSpec::Px(rect.height));
            if join {
                layout.border_width = Some(nana_ui_core::space::XXS);
                layout.theme.border_width =
                    Some(nana_ui_runtime::__framework::theme_intent::space(
                        nana_ui_core::SpacingStep::Xxs,
                    ));
                style.set_background(Some(SemanticColorRole::AccentSoft));
                style.set_border(Some(SemanticColorRole::Accent));
                style.set_radius(Some(nana_ui_core::RadiusTier::Sm));
            } else {
                style.set_background(Some(SemanticColorRole::Accent));
            }
        }
        None => layout.display = Some(DisplaySpec::None),
    }
    style
}

/// Ratios aside: whether the nodes built for one tree fit another.
fn shape_of(node: &AreaNode) -> AreaNode {
    match node {
        AreaNode::Area { id } => AreaNode::Area { id: id.clone() },
        AreaNode::Split {
            axis,
            first,
            second,
            ..
        } => AreaNode::Split {
            axis: *axis,
            ratio: 0.0,
            first: Box::new(shape_of(first)),
            second: Box::new(shape_of(second)),
        },
    }
}

/// Whether `node` holds the maximized area (or any area when none is).
fn holds(node: &AreaNode, maximized: Option<&str>) -> bool {
    match (node, maximized) {
        (_, None) => true,
        (AreaNode::Area { id }, Some(max)) => id == max,
        (AreaNode::Split { first, second, .. }, max) => holds(first, max) || holds(second, max),
    }
}

const BAR_POINTER: NodePointerHooks<AreaBar> = NodePointerHooks {
    moved: bar_moved,
    left: |_, _| Ok(()),
    pressed: |cx, bar, pointer| {
        if pointer.button != 0 || !cx.read(bar, |bar| bar.resizable)? {
            return Ok(false);
        }
        cx.update_component(bar, |bar, _| bar.dragging = true)?;
        Ok(true)
    },
    released: |cx, bar, _| {
        let (layout, was_dragging) = cx.read(bar, |bar| (bar.layout, bar.dragging))?;
        if was_dragging {
            cx.update_component(bar, |bar, _| bar.dragging = false)?;
            if let Some(layout) = cx.view_entity::<AreaLayout>(layout) {
                AreaLayout::emit_change(cx, layout, AreaChange::Resized)?;
            }
        }
        Ok(was_dragging)
    },
    wheel: no_wheel,
};

const CORNER_POINTER: NodePointerHooks<AreaCorner> = NodePointerHooks {
    moved: corner_moved,
    left: |cx, corner| {
        // a cancelled press: nothing happens
        let layout = cx.read(corner, |corner| corner.layout)?;
        if let Some(layout) = cx.view_entity::<AreaLayout>(layout)
            && cx.read(layout, |layout| layout.drag.is_some())?
        {
            cx.update_component(layout, |layout, _| layout.drag = None)?;
        }
        Ok(())
    },
    pressed: corner_pressed,
    released: corner_released,
    wheel: no_wheel,
};

fn no_wheel<C: View>(
    _: &mut AppContext,
    _: Entity<C>,
    _: NodeWheel,
) -> Result<bool, FrameworkError> {
    Ok(false)
}

/// The pointer in layout px.
fn absolute(cx: &AppContext, node: StableNodeId, pointer: &NodePointer) -> Option<(f32, f32)> {
    let origin = world_component_layout_box(cx.world(), node)?;
    Some((pointer.x + origin.x, pointer.y + origin.y))
}

fn bar_moved(
    cx: &mut AppContext,
    bar: Entity<AreaBar>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if !pointer.captured || !cx.read(bar, |bar| bar.resizable)? {
        return Ok(false);
    }
    let (layout, path, axis) = cx.read(bar, |bar| (bar.layout, bar.path.clone(), bar.axis))?;
    let Some(layout) = cx.view_entity::<AreaLayout>(layout) else {
        return Ok(false);
    };
    let (Some(at), Some(span)) = (
        absolute(cx, bar.stable_id(), &pointer),
        cx.world()
            .parent_id(bar.stable_id())
            .and_then(|container| world_component_layout_box(cx.world(), container)),
    ) else {
        return Ok(true);
    };
    let (gap, min) = cx.read(layout, |layout| (layout.gap, layout.min_size))?;
    let (start, extent, at) = match axis {
        AreaAxis::Horizontal => (span.x, span.width, at.0),
        AreaAxis::Vertical => (span.y, span.height, at.1),
    };
    let usable = (extent - gap).max(1.0);
    let ratio = model::clamp_ratio((at - start - gap / 2.0) / usable, extent, gap, min);
    cx.update_component(layout, |layout, _| {
        layout.model.set_ratio(&path, ratio);
    })?;
    Ok(true)
}

fn corner_pressed(
    cx: &mut AppContext,
    corner: Entity<AreaCorner>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if pointer.button != 0 {
        return Ok(false);
    }
    let (layout, area, active) = cx.read(corner, |corner| {
        (corner.layout, corner.area.clone(), corner.active)
    })?;
    if !active {
        return Ok(false);
    }
    let (Some(layout), Some(origin)) = (
        cx.view_entity::<AreaLayout>(layout),
        absolute(cx, corner.stable_id(), &pointer),
    ) else {
        return Ok(false);
    };
    let permitted = cx.read(layout, |layout| {
        (layout.capabilities.split || layout.capabilities.join)
            && !layout.model.area(&area).is_some_and(|a| a.collapsed)
    })?;
    if !permitted {
        return Ok(false);
    }
    cx.update_component(layout, |layout, _| {
        layout.drag = Some(CornerDrag {
            area,
            origin,
            action: None,
        });
    })?;
    Ok(true)
}

fn corner_moved(
    cx: &mut AppContext,
    corner: Entity<AreaCorner>,
    pointer: NodePointer,
) -> Result<bool, FrameworkError> {
    if !pointer.captured {
        return Ok(false);
    }
    let layout = cx.read(corner, |corner| corner.layout)?;
    let (Some(layout), Some(at)) = (
        cx.view_entity::<AreaLayout>(layout),
        absolute(cx, corner.stable_id(), &pointer),
    ) else {
        return Ok(false);
    };
    let Some(drag) = cx.read(layout, |layout| layout.drag.clone())? else {
        return Ok(true);
    };
    let action = AreaLayout::corner_action(cx, layout, &drag, at)?;
    if action != drag.action {
        cx.update_component(layout, |layout, _| {
            if let Some(drag) = layout.drag.as_mut() {
                drag.action = action;
            }
        })?;
    }
    Ok(true)
}

fn corner_released(
    cx: &mut AppContext,
    corner: Entity<AreaCorner>,
    _: NodePointer,
) -> Result<bool, FrameworkError> {
    let layout = cx.read(corner, |corner| corner.layout)?;
    let Some(layout) = cx.view_entity::<AreaLayout>(layout) else {
        return Ok(false);
    };
    let (drag, capabilities) =
        cx.read(layout, |layout| (layout.drag.clone(), layout.capabilities))?;
    let Some(drag) = drag else {
        return Ok(true);
    };
    cx.update_component(layout, |layout, _| layout.drag = None)?;
    match drag.action {
        Some(CornerAction::Split { axis, ratio }) if capabilities.split => {
            AreaLayout::split_area(cx, layout, &drag.area, axis, ratio)?;
        }
        Some(CornerAction::Join { remove }) if capabilities.join => {
            AreaLayout::join_areas(cx, layout, &drag.area, &remove)?;
        }
        _ => {}
    }
    Ok(true)
}

pub struct AreaLayoutBind<'a> {
    cx: &'a mut AppContext,
    layout: Entity<AreaLayout>,
}

impl<'a> AreaLayoutBind<'a> {
    pub fn boxes(&self) -> Result<Vec<(String, LayoutBox)>, FrameworkError> {
        AreaLayout::boxes(self.cx, self.layout)
    }

    pub fn assemble(&mut self) -> Result<bool, FrameworkError> {
        AreaLayout::assemble(self.cx, self.layout)
    }

    pub fn split(
        &mut self,
        area: &str,
        axis: AreaAxis,
        ratio: f32,
    ) -> Result<Option<String>, FrameworkError> {
        AreaLayout::split_area(self.cx, self.layout, area, axis, ratio)
    }

    pub fn join(&mut self, keep: &str, remove: &str) -> Result<bool, FrameworkError> {
        AreaLayout::join_areas(self.cx, self.layout, keep, remove)
    }

    pub fn toggle_maximized(&mut self, area: Option<&str>) -> Result<(), FrameworkError> {
        AreaLayout::toggle_maximized(self.cx, self.layout, area)
    }

    pub fn set_collapsed(&mut self, area: &str, collapsed: bool) -> Result<bool, FrameworkError> {
        AreaLayout::set_collapsed(self.cx, self.layout, area, collapsed)
    }

    pub fn set_capabilities(
        &mut self,
        capabilities: AreaCapabilities,
    ) -> Result<(), FrameworkError> {
        AreaLayout::set_capabilities(self.cx, self.layout, capabilities)
    }

    pub fn set_editor(&mut self, area: &str, editor: &str) -> Result<bool, FrameworkError> {
        AreaLayout::set_editor(self.cx, self.layout, area, editor)
    }

    pub fn set_labels<E: Into<String>, L: Into<Arc<str>>>(
        &mut self,
        labels: impl IntoIterator<Item = (E, L)>,
    ) -> Result<(), FrameworkError> {
        AreaLayout::set_labels(self.cx, self.layout, labels)
    }

    pub fn set_editor_select(
        &mut self,
        select: Option<AreaEditorSelect>,
    ) -> Result<(), FrameworkError> {
        AreaLayout::set_editor_select(self.cx, self.layout, select)
    }

    pub fn set_layout(&mut self, model: AreaLayoutModel) -> Result<(), FrameworkError> {
        AreaLayout::set_layout(self.cx, self.layout, model)
    }
}

impl AreaLayout {
    pub fn bind(cx: &mut AppContext, layout: Entity<AreaLayout>) -> AreaLayoutBind<'_> {
        AreaLayoutBind { cx, layout }
    }

    /// Each shown area's box as last laid out, by id: where to put an
    /// overlay over an area, or a pointer in a test.
    pub fn boxes(
        cx: &AppContext,
        layout: Entity<AreaLayout>,
    ) -> Result<Vec<(String, LayoutBox)>, FrameworkError> {
        let parts = cx_assembled_slot::<AreaParts>(cx, layout.stable_id()).cloned();
        Ok(parts
            .map(|parts| {
                parts
                    .nodes
                    .iter()
                    .filter_map(|part| match part {
                        AreaPart::Area { id, frame, .. } => {
                            // a hidden frame keeps its last box
                            let shown = cx
                                .read(Entity::<AreaBox>::from_stable_id(*frame), |frame| {
                                    frame.style.layout.display.is_none()
                                })
                                .unwrap_or(false);
                            world_component_layout_box(cx.world(), *frame)
                                .filter(|b| shown && b.width > 0.0 && b.height > 0.0)
                                .map(|b| (id.clone(), b))
                        }
                        AreaPart::Split { .. } => None,
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// What a corner drag at `at` would do: split its own area along the
    /// way it has moved most, or join the area it is over into its own.
    fn corner_action(
        cx: &AppContext,
        layout: Entity<AreaLayout>,
        drag: &CornerDrag,
        at: (f32, f32),
    ) -> Result<Option<CornerAction>, FrameworkError> {
        let (dx, dy) = (at.0 - drag.origin.0, at.1 - drag.origin.1);
        if dx.abs().max(dy.abs()) < DRAG_SLOP {
            return Ok(None);
        }
        let boxes = Self::boxes(cx, layout)?;
        let Some((over, bounds)) = boxes.iter().find(|(_, b)| b.contains(at.0, at.1)).cloned()
        else {
            return Ok(None);
        };
        let (model, min, capabilities) = cx.read(layout, |layout| {
            (layout.model.clone(), layout.min_size, layout.capabilities)
        })?;
        if over == drag.area {
            if !capabilities.split {
                return Ok(None);
            }
            let (axis, ratio, extent) = if dx.abs() >= dy.abs() {
                (
                    AreaAxis::Horizontal,
                    (at.0 - bounds.x) / bounds.width,
                    bounds.width,
                )
            } else {
                (
                    AreaAxis::Vertical,
                    (at.1 - bounds.y) / bounds.height,
                    bounds.height,
                )
            };
            // both halves at least the minimum
            if extent * ratio < min || extent * (1.0 - ratio) < min {
                return Ok(None);
            }
            return Ok(Some(CornerAction::Split { axis, ratio }));
        }
        Ok((capabilities.join && model.can_join(&drag.area, &over))
            .then_some(CornerAction::Join { remove: over }))
    }

    fn emit_change(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        change: AreaChange,
    ) -> Result<(), FrameworkError> {
        cx.update_component(layout, |layout, view| {
            let model = layout.model.clone();
            view.emit(AreaLayoutChanged { change, model });
        })
    }

    /// Cut `area` along `axis`, the first half `ratio` of it. Answers the
    /// new area's id. Returns `None` if [`AreaCapabilities::split`] is false.
    pub fn split_area(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        area: &str,
        axis: AreaAxis,
        ratio: f32,
    ) -> Result<Option<String>, FrameworkError> {
        let new = cx.update_component(layout, |layout, _| {
            if !layout.capabilities.split {
                return None;
            }
            let new = layout.model.fresh_id();
            layout
                .model
                .split(area, axis, ratio, new.clone())
                .then_some(new)
        })?;
        if let Some(new) = &new {
            Self::emit_change(
                cx,
                layout,
                AreaChange::Split {
                    area: area.to_owned(),
                    new: new.clone(),
                },
            )?;
        }
        Ok(new)
    }

    /// Join `remove` into `keep`, the two halves of one split. Returns `false`
    /// if [`AreaCapabilities::join`] is false.
    pub fn join_areas(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        keep: &str,
        remove: &str,
    ) -> Result<bool, FrameworkError> {
        let joined = cx.update_component(layout, |layout, _| {
            layout.capabilities.join && layout.model.join(keep, remove)
        })?;
        if joined {
            Self::emit_change(
                cx,
                layout,
                AreaChange::Joined {
                    kept: keep.to_owned(),
                    removed: remove.to_owned(),
                },
            )?;
        }
        Ok(joined)
    }

    /// Maximize `area` over the whole layout, or restore when it already is
    /// (`None` restores). No-op if [`AreaCapabilities::maximize`] is false.
    pub fn toggle_maximized(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        area: Option<&str>,
    ) -> Result<(), FrameworkError> {
        if !cx.read(layout, |layout| layout.capabilities.maximize)? {
            return Ok(());
        }
        let maximized = cx.update_component(layout, |layout, _| {
            layout.model.toggle_maximized(area);
            layout.model.maximized.clone()
        })?;
        Self::emit_change(cx, layout, AreaChange::Maximized(maximized))
    }

    /// Collapse or expand `area`. Emits [`AreaChange::Collapsed`] and returns
    /// `true` when the state changed.
    pub fn set_collapsed(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        area: &str,
        collapsed: bool,
    ) -> Result<bool, FrameworkError> {
        let changed = cx.update_component(layout, |layout, _| {
            layout.model.set_collapsed(area, collapsed)
        })?;
        if changed {
            Self::emit_change(
                cx,
                layout,
                AreaChange::Collapsed {
                    area: area.to_owned(),
                    collapsed,
                },
            )?;
        }
        Ok(changed)
    }

    /// Update [`AreaLayout::capabilities`]; clears any in-progress corner drag
    /// if splitting and joining are both disabled.
    pub fn set_capabilities(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        capabilities: AreaCapabilities,
    ) -> Result<(), FrameworkError> {
        cx.update_component(layout, |layout, _| {
            layout.capabilities = capabilities;
            if !capabilities.split && !capabilities.join {
                layout.drag = None;
            }
        })
    }

    /// Show `editor` in `area`. Its `editor:` content moves there; a content
    /// keyed by the area's id is the application's to swap.
    pub fn set_editor(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        area: &str,
        editor: &str,
    ) -> Result<bool, FrameworkError> {
        let set = cx.update_component(layout, |layout, _| {
            let set = layout.model.area(area).is_some_and(|a| a.editor != editor)
                && layout.model.set_editor(area, editor);
            if set {
                layout.hosts.insert(editor.to_owned(), area.to_owned());
            }
            set
        })?;
        if set {
            Self::emit_change(
                cx,
                layout,
                AreaChange::Editor {
                    area: area.to_owned(),
                },
            )?;
        }
        Ok(set)
    }

    /// Rename the areas for assistive technology, `(editor type id, label)`,
    /// for instance after the interface's language changed; see
    /// [`AreaLayout::labels`]. The layout itself does not change.
    pub fn set_labels<E: Into<String>, L: Into<Arc<str>>>(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        labels: impl IntoIterator<Item = (E, L)>,
    ) -> Result<(), FrameworkError> {
        let labels = labels
            .into_iter()
            .map(|(editor, label)| (editor.into(), label.into()))
            .collect();
        cx.update_component(layout, |layout, _| layout.labels = labels)
    }

    /// Change the headers' editor type select, or remove it (`None`); see
    /// [`AreaLayout::editor_select`]. The layout itself does not change.
    pub fn set_editor_select(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        select: Option<AreaEditorSelect>,
    ) -> Result<(), FrameworkError> {
        cx.update_component(layout, |layout, _| layout.editor_select = select)
    }

    /// Show `model` instead, a saved layout or another workspace. Contents
    /// keep their state: an area in both layouts keeps its content, the
    /// others' wait hidden.
    pub fn set_layout(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        model: AreaLayoutModel,
    ) -> Result<(), FrameworkError> {
        model.validate().map_err(|_| FrameworkError::InvalidInput)?;
        cx.update_component(layout, |layout, _| {
            layout.model = model;
            layout.hosts.clear();
            layout.drag = None;
        })?;
        Self::emit_change(cx, layout, AreaChange::Replaced)
    }

    /// Build the area tree's nodes, or update them when only ratios, the
    /// maximized area or a drag's preview changed; place each keyed content
    /// and header in its area.
    pub fn assemble(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
    ) -> Result<bool, FrameworkError> {
        let document = cx
            .world()
            .node(layout.stable_id())
            .map(|node| node.document)
            .ok_or(FrameworkError::MissingView(layout.stable_id()))?;
        let snapshot = cx.read(layout, Clone::clone)?;
        let shape = shape_of(&snapshot.model.root);
        let existing_parts = cx_assembled_slot::<AreaParts>(cx, layout.stable_id()).cloned();
        let alive = existing_parts.filter(|parts| {
            [parts.top, parts.preview, parts.stash]
                .iter()
                .all(|id| cx.world().contains(*id))
        });
        let created = alive.as_ref().is_none_or(|parts| parts.shape != shape);
        let mut gone = Vec::new();
        let mut parts = match alive {
            Some(parts) if parts.shape == shape => parts,
            old => {
                // areas that stay keep their nodes: a corner holding the
                // pointer must outlive the split it made
                let mut reuse = std::collections::HashMap::new();
                let (preview, stash) = match &old {
                    Some(old) => {
                        for part in &old.nodes {
                            if let AreaPart::Area {
                                id,
                                frame,
                                header,
                                content,
                                corners,
                                select,
                            } = part
                                && snapshot.model.area(id).is_some()
                            {
                                reuse.insert(
                                    id.clone(),
                                    (*frame, *header, *content, *corners, *select),
                                );
                            }
                        }
                        let top_reused = reuse.values().any(|(frame, ..)| *frame == old.top);
                        if !top_reused {
                            gone.push(old.top);
                        }
                        (old.preview, old.stash)
                    }
                    None => (
                        cx.create_detached_component(
                            document,
                            AreaBox::new("area-preview", preview_style(None, false)),
                        )?
                        .stable_id(),
                        cx.create_detached_component(
                            document,
                            AreaBox::new("area-stash", hidden_style()),
                        )?
                        .stable_id(),
                    ),
                };
                let mut nodes = Vec::new();
                let top = Self::build_area_node(
                    cx,
                    document,
                    layout.stable_id(),
                    &snapshot.model.root,
                    &mut Vec::new(),
                    &mut nodes,
                    &mut reuse,
                )?;
                AreaParts {
                    shape,
                    top,
                    nodes,
                    preview,
                    stash,
                }
            }
        };

        Self::assemble_editor_selects(cx, layout, document, &snapshot, &mut parts)?;

        // contents into their areas, the rest to wait
        let model = &snapshot.model;
        let hosts = Self::editor_hosts(cx, layout, &snapshot, &parts);
        let mut placed = Vec::new();
        for part in &parts.nodes {
            let AreaPart::Area {
                id,
                header,
                content,
                ..
            } = part
            else {
                continue;
            };
            let mut keys = vec![(id.clone(), *content), (format!("{id}:header"), *header)];
            if let Some(area) = model.area(id)
                && hosts.get(area.editor.as_str()) == Some(id)
            {
                let key = editor_key(&area.editor);
                keys.push((format!("{key}:header"), *header));
                keys.push((key, *content));
            }
            for (key, slot) in keys {
                if let Some(child) = cx
                    .assembled_child(layout.stable_id(), &key)
                    .filter(|child| cx.world().contains(*child))
                {
                    if cx.world().parent_id(child) != Some(slot) {
                        cx.place_assembled(child, slot)?;
                    }
                    placed.push(child);
                }
            }
        }
        for (_, child) in cx_assembled_children(cx, layout.stable_id()) {
            if !placed.contains(&child)
                && cx.world().contains(child)
                && cx.world().parent_id(child) != Some(parts.stash)
            {
                cx.place_assembled(child, parts.stash)?;
            }
        }

        // sizes, the maximized area, collapsed subtrees, the preview
        let maximized = model.maximized.as_deref();
        let default_header_height = world_node_theme(cx.world(), layout.stable_id())
            .metrics()
            .small_control_height();
        let collapsed_height = effective_header_height(snapshot.chrome, default_header_height);
        let collapsed_width = effective_collapsed_width(snapshot.chrome, default_header_height);
        let gap = snapshot.gap;
        let mut shown = Vec::new();
        collect_shown(
            model,
            &model.root,
            maximized,
            true,
            SideSizing::Grow(1.0),
            None,
            gap,
            collapsed_width,
            collapsed_height,
            snapshot.capabilities.resize,
            &mut shown,
        );
        let mut index = 0;
        let corner_capability = snapshot.capabilities.split || snapshot.capabilities.join;
        for part in &parts.nodes {
            match part {
                AreaPart::Split {
                    axis,
                    container,
                    bar,
                    ..
                } => {
                    let info = shown[index];
                    index += 1;
                    let axis = *axis;
                    let next_container = container_style(axis, info.sizing, info.visible);
                    let container_entity = Entity::<AreaBox>::from_stable_id(*container);
                    if cx.read(container_entity, |c| c.style != next_container)? {
                        cx.update_component(container_entity, |container, _| {
                            container.style = next_container;
                        })?;
                    }
                    let next_bar = bar_style(
                        axis,
                        gap,
                        info.visible && info.both_visible,
                        info.bar_resizable,
                    );
                    let bar_entity = Entity::<AreaBar>::from_stable_id(*bar);
                    if cx.read(bar_entity, |b| {
                        b.style != next_bar || b.resizable != info.bar_resizable
                    })? {
                        cx.update_component(bar_entity, |bar, _| {
                            bar.style = next_bar;
                            bar.resizable = info.bar_resizable;
                            if !info.bar_resizable {
                                bar.dragging = false;
                            }
                        })?;
                    }
                }
                AreaPart::Area {
                    id,
                    frame,
                    header,
                    content,
                    corners,
                    ..
                } => {
                    let info = shown[index];
                    index += 1;
                    let collapsed = maximized != Some(id.as_str())
                        && model.area(id).is_some_and(|area| area.collapsed);
                    let editor = model.area(id).map(|area| {
                        snapshot
                            .labels
                            .get(&area.editor)
                            .cloned()
                            .unwrap_or_else(|| Arc::from(area.editor.as_str()))
                    });
                    let next_frame = frame_style(info.sizing, info.visible, snapshot.chrome);
                    let next_a11y = AccessibilityState {
                        role: AccessibilityRole::Region,
                        label: editor,
                        ..AccessibilityState::default()
                    };
                    let frame_entity = Entity::<AreaBox>::from_stable_id(*frame);
                    if cx.read(frame_entity, |f| {
                        f.style != next_frame || f.accessibility != next_a11y
                    })? {
                        cx.update_component(frame_entity, |frame, _| {
                            frame.style = next_frame;
                            frame.accessibility = next_a11y;
                        })?;
                    }
                    let next_header = header_style(snapshot.chrome, info.horizontal_collapsed);
                    let header_entity = Entity::<AreaBox>::from_stable_id(*header);
                    if cx.read(header_entity, |h| h.style != next_header)? {
                        cx.update_component(header_entity, |header, _| {
                            header.style = next_header;
                        })?;
                    }
                    let next_content = content_style(!collapsed);
                    let next_content_a11y = AccessibilityState {
                        hidden: collapsed,
                        ..AccessibilityState::default()
                    };
                    let content_entity = Entity::<AreaBox>::from_stable_id(*content);
                    if cx.read(content_entity, |c| {
                        c.style != next_content || c.accessibility != next_content_a11y
                    })? {
                        cx.update_component(content_entity, |content, _| {
                            content.style = next_content;
                            content.accessibility = next_content_a11y;
                        })?;
                    }
                    let corner_active = !collapsed && corner_capability;
                    for (corner_index, corner_id) in corners.iter().enumerate() {
                        let next_corner = corner_style(corner_index == 1, corner_active);
                        let corner_entity = Entity::<AreaCorner>::from_stable_id(*corner_id);
                        if cx.read(corner_entity, |c| {
                            c.style != next_corner || c.active != corner_active
                        })? {
                            cx.update_component(corner_entity, |corner, _| {
                                corner.style = next_corner;
                                corner.active = corner_active;
                            })?;
                        }
                    }
                }
            }
        }
        let preview = Self::area_preview(cx, layout, &snapshot)?;
        let next_preview = preview_style(
            preview.map(|(rect, _)| rect),
            preview.is_some_and(|(_, j)| j),
        );
        let preview_entity = Entity::<AreaBox>::from_stable_id(parts.preview);
        if cx.read(preview_entity, |p| p.style != next_preview)? {
            cx.update_component(preview_entity, |p, _| {
                p.style = next_preview;
            })?;
        }

        append_children(
            cx,
            layout.stable_id(),
            &[parts.top, parts.preview, parts.stash],
        )?;
        if !gone.is_empty() {
            let mut mutations = MutationQueue::new();
            for id in gone {
                mutations.despawn_subtree(id);
            }
            cx_commit_mutations(cx, mutations)?;
        }
        if cx_assembled_slot::<AreaParts>(cx, layout.stable_id()) != Some(&parts) {
            parts.shape = shape_of(&model.root);
            cx_set_assembled_slot(cx, layout.stable_id(), parts);
        }
        Ok(created)
    }

    /// Build the nodes for `node`; answers its root.
    fn build_area_node(
        cx: &mut AppContext,
        document: DocumentId,
        layout: StableNodeId,
        node: &AreaNode,
        path: &mut Vec<bool>,
        out: &mut Vec<AreaPart>,
        reuse: &mut ReusedAreas,
    ) -> Result<StableNodeId, FrameworkError> {
        match node {
            AreaNode::Area { id } => {
                if let Some((frame, header, content, corners, select)) = reuse.remove(id) {
                    out.push(AreaPart::Area {
                        id: id.clone(),
                        frame,
                        header,
                        content,
                        corners,
                        select,
                    });
                    return Ok(frame);
                }
                let frame = cx
                    .create_detached_component(
                        document,
                        AreaBox::new(
                            "area",
                            frame_style(SideSizing::Grow(1.0), true, AreaChrome::default()),
                        ),
                    )?
                    .stable_id();
                let header = cx
                    .create_detached_component(
                        document,
                        AreaBox::new("area-header", header_style(AreaChrome::default(), false)),
                    )?
                    .stable_id();
                let content = cx
                    .create_detached_component(
                        document,
                        AreaBox::new("area-content", content_style(true)),
                    )?
                    .stable_id();
                let mut corners = [frame; 2];
                for (index, corner) in corners.iter_mut().enumerate() {
                    *corner = cx
                        .create_detached_component(
                            document,
                            AreaCorner {
                                layout,
                                area: id.clone(),
                                style: corner_style(index == 1, true),
                                active: true,
                            },
                        )?
                        .stable_id();
                }
                append_children(cx, frame, &[header, content, corners[0], corners[1]])?;
                out.push(AreaPart::Area {
                    id: id.clone(),
                    frame,
                    header,
                    content,
                    corners,
                    select: None,
                });
                Ok(frame)
            }
            AreaNode::Split {
                axis,
                first,
                second,
                ..
            } => {
                let container = cx
                    .create_detached_component(
                        document,
                        AreaBox::new(
                            "area-split",
                            container_style(*axis, SideSizing::Grow(1.0), true),
                        ),
                    )?
                    .stable_id();
                let bar = cx
                    .create_detached_component(
                        document,
                        AreaBar {
                            layout,
                            path: path.clone(),
                            axis: *axis,
                            style: NodeStyle::default(),
                            dragging: false,
                            resizable: true,
                        },
                    )?
                    .stable_id();
                let at = out.len();
                out.push(AreaPart::Split {
                    path: path.clone(),
                    axis: *axis,
                    container,
                    bar,
                    first: container,
                    second: container,
                });
                path.push(false);
                let one = Self::build_area_node(cx, document, layout, first, path, out, reuse)?;
                path.pop();
                path.push(true);
                let two = Self::build_area_node(cx, document, layout, second, path, out, reuse)?;
                path.pop();
                if let AreaPart::Split { first, second, .. } = &mut out[at] {
                    *first = one;
                    *second = two;
                }
                append_children(cx, container, &[one, bar, two])?;
                Ok(container)
            }
        }
    }

    /// What the preview shows for the drag in progress, in the layout's own
    /// px, and whether it is a join.
    fn area_preview(
        cx: &AppContext,
        layout: Entity<AreaLayout>,
        snapshot: &AreaLayout,
    ) -> Result<Option<(LayoutBox, bool)>, FrameworkError> {
        let Some(drag) = &snapshot.drag else {
            return Ok(None);
        };
        let Some(action) = &drag.action else {
            return Ok(None);
        };
        let Some(origin) = world_component_layout_box(cx.world(), layout.stable_id()) else {
            return Ok(None);
        };
        let boxes = Self::boxes(cx, layout)?;
        let local = |b: LayoutBox| LayoutBox {
            x: b.x - origin.x,
            y: b.y - origin.y,
            ..b
        };
        Ok(match action {
            CornerAction::Split { axis, ratio } if snapshot.capabilities.split => {
                boxes.iter().find(|(id, _)| *id == drag.area).map(|(_, b)| {
                    let line = match axis {
                        AreaAxis::Horizontal => LayoutBox {
                            x: b.x + b.width * ratio - PREVIEW_LINE / 2.0,
                            width: PREVIEW_LINE,
                            ..*b
                        },
                        AreaAxis::Vertical => LayoutBox {
                            y: b.y + b.height * ratio - PREVIEW_LINE / 2.0,
                            height: PREVIEW_LINE,
                            ..*b
                        },
                    };
                    (local(line), false)
                })
            }
            CornerAction::Join { remove } if snapshot.capabilities.join => boxes
                .iter()
                .find(|(id, _)| id == remove)
                .map(|(_, b)| (local(*b), true)),
            _ => None,
        })
    }

    /// Give each header its editor type select (or take it away), showing
    /// the area's editor among the layout's choices.
    fn assemble_editor_selects(
        cx: &mut AppContext,
        layout: Entity<AreaLayout>,
        document: DocumentId,
        snapshot: &AreaLayout,
        parts: &mut AreaParts,
    ) -> Result<(), FrameworkError> {
        let name = |editor: &str| {
            snapshot
                .labels
                .get(editor)
                .cloned()
                .unwrap_or_else(|| Arc::from(editor))
        };
        for part in &mut parts.nodes {
            let AreaPart::Area {
                id, header, select, ..
            } = part
            else {
                continue;
            };
            let Some(choice) = &snapshot.editor_select else {
                if let Some(node) = select.take() {
                    let mut mutations = MutationQueue::new();
                    mutations.despawn_subtree(node);
                    cx_commit_mutations(cx, mutations)?;
                }
                continue;
            };
            let node = match *select {
                Some(node) if cx.world().contains(node) => node,
                _ => {
                    let mut field = Select::new(None::<&str>)
                        .size(nana_ui_core::ControlSize::Small)
                        .fit_options(true);
                    {
                        let layout = Arc::make_mut(&mut field.style.layout);
                        layout.width = Some(LengthSpec::Shrink);
                        layout.flex_shrink = Some(0.0);
                    }
                    let field = cx.create_detached_component(document, field)?;
                    // first in the header, before the application's controls
                    let first = cx
                        .world()
                        .node(*header)
                        .and_then(|node| node.children.first().copied());
                    let mut mutations = MutationQueue::new();
                    mutations.insert(*header, field.stable_id(), first);
                    cx_commit_mutations(cx, mutations)?;
                    let area = id.clone();
                    cx.observe(field, layout, move |layout, e: &SelectChanged, cx| {
                        let editor = e.value.to_string();
                        if layout.model.area(&area).is_none_or(|a| a.editor == editor) {
                            return;
                        }
                        layout.model.set_editor(&area, editor.clone());
                        layout.hosts.insert(editor, area.clone());
                        cx.emit(AreaLayoutChanged {
                            change: AreaChange::Editor { area: area.clone() },
                            model: layout.model.clone(),
                        });
                        cx.reassemble();
                    })?;
                    *select = Some(field.stable_id());
                    field.stable_id()
                }
            };
            let editor = snapshot.model.area(id).map(|area| area.editor.clone());
            let mut options: Vec<SelectOption> = choice
                .editors
                .iter()
                .map(|e| SelectOption::new(e.as_str(), name(e)))
                .collect();
            // an editor the choices leave out still shows as the value
            if let Some(editor) = &editor
                && !choice.editors.contains(editor)
            {
                options.push(SelectOption::new(editor.as_str(), name(editor)));
            }
            let value = editor.map(Arc::<str>::from);
            let label = choice.label.clone().unwrap_or_else(|| {
                Arc::clone(&world_framework_strings(cx.world()).area_editor_type)
            });
            let field = Entity::<Select>::from_stable_id(node);
            let stale = cx.read(field, |field| {
                field.options != options
                    || field.value != value
                    || field.label.as_ref() != Some(&label)
            })?;
            if stale {
                cx.update_component(field, |field, _| {
                    field.options = options;
                    field.value = value;
                    field.label = Some(label);
                })?;
            }
        }
        Ok(())
    }

    /// The area each `editor:` content goes to, by editor type: one area per
    /// type, the one it was last chosen in, else the one holding it, else
    /// the first; a shown area first. An area with a content keyed by its own
    /// id takes none.
    fn editor_hosts(
        cx: &AppContext,
        layout: Entity<AreaLayout>,
        snapshot: &AreaLayout,
        parts: &AreaParts,
    ) -> std::collections::HashMap<String, String> {
        let keyed = |key: &str| {
            cx.assembled_child(layout.stable_id(), key)
                .filter(|child| cx.world().contains(*child))
        };
        let model = &snapshot.model;
        let areas: Vec<(&str, &str, StableNodeId, StableNodeId)> = parts
            .nodes
            .iter()
            .filter_map(|part| match part {
                AreaPart::Area {
                    id,
                    header,
                    content,
                    ..
                } => model
                    .area(id)
                    .map(|area| (id.as_str(), area.editor.as_str(), *header, *content)),
                AreaPart::Split { .. } => None,
            })
            .collect();
        let shown = |id: &str| model.maximized.as_deref().is_none_or(|max| max == id);
        let mut hosts = std::collections::HashMap::new();
        for &(_, editor, ..) in &areas {
            if hosts.contains_key(editor) {
                continue;
            }
            let key = editor_key(editor);
            let Some(child) = keyed(&key).or_else(|| keyed(&format!("{key}:header"))) else {
                continue;
            };
            let candidates: Vec<&str> = areas
                .iter()
                .filter(|(id, e, ..)| *e == editor && keyed(id).is_none())
                .map(|(id, ..)| *id)
                .collect();
            let holder = cx.world().parent_id(child).and_then(|slot| {
                areas
                    .iter()
                    .find(|(_, _, header, content)| slot == *header || slot == *content)
                    .map(|(id, ..)| *id)
            });
            let preferred: Vec<&str> = snapshot
                .hosts
                .get(editor)
                .map(String::as_str)
                .into_iter()
                .chain(holder)
                .chain(candidates.iter().copied())
                .filter(|id| candidates.contains(id))
                .collect();
            if let Some(host) = preferred.iter().find(|id| shown(id)).or(preferred.first()) {
                hosts.insert(editor.to_owned(), (*host).to_owned());
            }
        }
        hosts
    }
}

/// An area's frame, header, content, corners and editor select, by id.
type ReusedAreas = std::collections::HashMap<
    String,
    (
        StableNodeId,
        StableNodeId,
        StableNodeId,
        [StableNodeId; 2],
        Option<StableNodeId>,
    ),
>;

#[derive(Debug, Clone, Copy)]
struct NodeLayoutInfo {
    visible: bool,
    sizing: SideSizing,
    both_visible: bool,
    bar_resizable: bool,
    horizontal_collapsed: bool,
}

/// For each tree node in build order: whether it shows, how it sizes within
/// its parent, whether both sides of a split show, whether its divider drags,
/// and whether a collapsed leaf is constrained horizontally.
#[allow(clippy::too_many_arguments)]
fn collect_shown(
    model: &AreaLayoutModel,
    node: &AreaNode,
    maximized: Option<&str>,
    visible: bool,
    sizing: SideSizing,
    constrained_axis: Option<AreaAxis>,
    gap: f32,
    collapsed_width: f32,
    collapsed_height: f32,
    can_resize: bool,
    out: &mut Vec<NodeLayoutInfo>,
) {
    match node {
        AreaNode::Area { id } => {
            let collapsed = model.area(id).is_some_and(|a| a.collapsed);
            out.push(NodeLayoutInfo {
                visible,
                sizing,
                both_visible: false,
                bar_resizable: false,
                horizontal_collapsed: collapsed && constrained_axis == Some(AreaAxis::Horizontal),
            });
        }
        AreaNode::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let one = visible && holds(first, maximized);
            let two = visible && holds(second, maximized);
            let c1 = model::collapsed_extent(
                model,
                first,
                *axis,
                gap,
                collapsed_width,
                collapsed_height,
            );
            let c2 = model::collapsed_extent(
                model,
                second,
                *axis,
                gap,
                collapsed_width,
                collapsed_height,
            );
            let bar_resizable = can_resize && c1.is_none() && c2.is_none();
            out.push(NodeLayoutInfo {
                visible,
                sizing,
                both_visible: one && two,
                bar_resizable,
                horizontal_collapsed: false,
            });
            let (s1, s2, fc, sc) = if one && two {
                match (c1, c2) {
                    (Some(e1), None) => (
                        SideSizing::Collapsed(e1),
                        SideSizing::Grow(1.0),
                        Some(*axis),
                        None,
                    ),
                    (None, Some(e2)) => (
                        SideSizing::Grow(1.0),
                        SideSizing::Collapsed(e2),
                        None,
                        Some(*axis),
                    ),
                    (Some(e1), Some(e2)) if constrained_axis == Some(*axis) => {
                        let total = e1 + e2;
                        let g1 = if total > 0.0 { e1 / total } else { 0.5 };
                        (
                            SideSizing::Grow(g1),
                            SideSizing::Grow(1.0 - g1),
                            Some(*axis),
                            Some(*axis),
                        )
                    }
                    _ => (
                        SideSizing::Grow(*ratio),
                        SideSizing::Grow(1.0 - *ratio),
                        constrained_axis,
                        constrained_axis,
                    ),
                }
            } else {
                (SideSizing::Grow(1.0), SideSizing::Grow(1.0), None, None)
            };
            collect_shown(
                model,
                first,
                maximized,
                one,
                s1,
                fc,
                gap,
                collapsed_width,
                collapsed_height,
                can_resize,
                out,
            );
            collect_shown(
                model,
                second,
                maximized,
                two,
                s2,
                sc,
                gap,
                collapsed_width,
                collapsed_height,
                can_resize,
                out,
            );
        }
    }
}
