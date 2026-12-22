use std::collections::HashSet;
use std::sync::Arc;

use nana_ui_core::{
    AlignSpec, CardKind, ControlSize, FlexDirection, Icon, LengthSpec, SemanticColorRole,
};

use super::row::{HintPlacement, SettingsRow};
use super::{document_of, reconcile_children};
use nana_ui_runtime::__framework::hooks::TypeBehavior;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::__framework::{
    card_project_visuals, card_resolved_style, cx_defer_post_flush, cx_watch_child_structures,
    theme_intent,
};
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, AppContext, Card, ComponentView, Divider, Entity,
    FrameworkError, IconVisual, Icons, InteractionState, InteractionStyle, MutationQueue, NodeKind,
    NodeStyle, SemanticPaint, StableNodeId, Stack, ToggleChanged, UiWorld,
};

fn stack_is_structural(stack: &Stack) -> bool {
    Stack::BEHAVIOR
        .inline_elision
        .is_some_and(|ops| ((ops.flags)(stack) & 0b100) != 0)
}

/// Surface grouping for settings rows.
///
/// [`Self::hint_placement`](field@Self::hint_placement) says where the hints of every
/// [`SettingsRow`] in the card go, through the groups inside, as on a
/// [`SettingsGroup`]: a card of inspector groups sets it once.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCard {
    pub title: Arc<str>,
    pub style: NodeStyle,
    /// Where the hints of the rows inside go; see
    /// [`SettingsGroup::hint_placement`](field@SettingsGroup::hint_placement).
    pub hint_placement: Option<HintPlacement>,
    /// Renders the card with the raised `SettingsGroup` surface painter and
    /// panel padding so standalone cards match grouped settings cards visually.
    pub raised: bool,
}

impl SettingsCard {
    pub fn new(title: impl Into<Arc<str>>) -> Self {
        Self {
            title: title.into(),
            style: NodeStyle::default(),
            hint_placement: None,
            raised: false,
        }
    }

    /// Put the hints of the rows inside where `placement` says.
    pub fn hint_placement(mut self, placement: HintPlacement) -> Self {
        self.hint_placement = Some(placement);
        self
    }

    /// Uses the raised `SettingsGroup` surface styling (`RadiusTier::Lg` +
    /// `RaisedSurfacePainter` + `SurfacePadding::Panel`).
    pub fn raised(mut self, raised: bool) -> Self {
        self.raised = raised;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn card(&self) -> Card {
        let mut card = if self.raised {
            Card::new().kind(CardKind::Flat)
        } else {
            Card::new().kind(CardKind::Surface)
        };
        if !self.title.is_empty() {
            card = card.title(Arc::clone(&self.title));
        }
        let mut style = self.style.clone();
        if self.raised {
            style = style.radius(nana_ui_core::RadiusTier::Lg).painter(
                nana_ui_runtime::view::RaisedSurfacePainter(nana_ui_core::RadiusTier::Lg),
            );
            if style.surface_padding_step().is_none() {
                style.set_surface_padding(Some(nana_ui_core::SurfacePadding::Panel));
            }
        }
        Arc::make_mut(&mut style.layout)
            .width
            .get_or_insert(LengthSpec::Fill);
        card.style = style;
        card
    }
}

impl ComponentView for SettingsCard {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::SETTINGS_CARD.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        lifecycle: Some(sync_settings_card),
        control: Some(&crate::view::controls::control_fields::SettingsCard),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-card".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        self.card().project(id, world, mutations);
    }
}

/// A column of settings rows and other content whose group edges follow what
/// is shown.
///
/// The first shown member of the group gets the group's edge air above it,
/// the last one below it, and a divided row draws no divider under the last
/// shown member — however the rows are shown or hidden. A [`SettingsRow`]
/// directly in the group has its `first_in_group` / `last_in_group` written
/// by the group; any other member (a badge, a value list, a row of buttons)
/// takes its place in the order without being written. The container of a
/// keyed list or a conditional block is read through, so its rows are
/// members in their own right. A [`Divider`] member is a separator:
/// it shows only between two shown members.
///
/// [`Self::hint_placement`](field@Self::hint_placement) says where the hints of the rows inside go, for
/// every [`SettingsRow`] below the group (through any container, a nested
/// group or card that sets its own aside); a row's own placement wins.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsGroup {
    pub style: NodeStyle,
    /// Where the hints of the rows inside go; `None` leaves it to the group
    /// or card around this one, and to [`HintPlacement::Below`] when none
    /// says.
    pub hint_placement: Option<HintPlacement>,
}

impl Default for SettingsGroup {
    fn default() -> Self {
        Self::new()
    }
}

impl SettingsGroup {
    pub fn new() -> Self {
        let mut style = NodeStyle::default();
        let layout = style.layout_mut();
        layout.direction = Some(FlexDirection::Column);
        layout.align_items = AlignSpec::Stretch;
        layout.width = Some(LengthSpec::Fill);
        Self {
            style,
            hint_placement: None,
        }
    }

    /// Put the hints of the rows inside where `placement` says; see
    /// [`Self::hint_placement`](field@Self::hint_placement).
    pub fn hint_placement(mut self, placement: HintPlacement) -> Self {
        self.hint_placement = Some(placement);
        self
    }

    /// Space between members.
    pub fn gap(mut self, gap: f32) -> Self {
        self.style.layout_mut().gap = Some(LengthSpec::Px(gap.max(0.0)));
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
}

impl ComponentView for SettingsGroup {
    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        lifecycle: Some(sync_settings_group),
        control: Some(&crate::view::controls::control_fields::SettingsGroup),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-group".into(),
        }
    }

    /// A member shown or hidden moves the group's edges.
    fn wants_child_reproject() -> bool {
        true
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

/// Whether `id` takes part in layout: neither hidden nor `display: none`.
pub(super) fn generates_box(world: &UiWorld, id: StableNodeId) -> bool {
    world.node_style(id).is_some_and(|style| {
        !style.layout.hidden && style.layout.display != Some(nana_ui_core::DisplaySpec::None)
    })
}

/// A group's members in order, read through structural containers, which
/// land in `containers`. A separator is listed whether it shows or not: the
/// group decides that.
fn group_members(
    context: &AppContext,
    node: StableNodeId,
    members: &mut Vec<(StableNodeId, bool)>,
    containers: &mut Vec<StableNodeId>,
) {
    let Some(snapshot) = context.world().node(node) else {
        return;
    };
    for child in snapshot.children {
        let separator = context
            .read(Entity::<Divider>::from_stable_id(child), |_| ())
            .is_ok();
        if separator {
            members.push((child, true));
            continue;
        }
        if !generates_box(context.world(), child) {
            continue;
        }
        let structural = context
            .read(Entity::<Stack>::from_stable_id(child), stack_is_structural)
            .unwrap_or(false);
        if structural {
            containers.push(child);
            group_members(context, child, members, containers);
        } else {
            members.push((child, false));
        }
    }
}

/// A row shown or hidden notifies its group (through any list or conditional
/// block container) so group edges update cleanly.
pub(super) fn sync_row_group(
    context: &mut AppContext,
    row: Entity<SettingsRow>,
) -> Result<(), FrameworkError> {
    let mut node = row.stable_id();
    while let Some(parent) = context.world().parent_id(node) {
        let group = Entity::<SettingsGroup>::from_stable_id(parent);
        if context.read(group, |_| ()).is_ok() {
            return sync_settings_group(context, group);
        }
        let structural = context
            .read(Entity::<Stack>::from_stable_id(parent), stack_is_structural)
            .unwrap_or(false);
        if !structural {
            break;
        }
        node = parent;
    }
    Ok(())
}

fn sync_settings_group(
    context: &mut AppContext,
    group: Entity<SettingsGroup>,
) -> Result<(), FrameworkError> {
    if cx_defer_post_flush(context, group.stable_id(), mark_settings_group_node) {
        return Ok(());
    }
    mark_settings_group(context, group)
}

fn mark_settings_group_node(
    context: &mut AppContext,
    group: StableNodeId,
) -> Result<(), FrameworkError> {
    mark_settings_group(context, Entity::from_stable_id(group))
}

/// Mark `group`'s edges now.
pub(crate) fn mark_settings_group(
    context: &mut AppContext,
    group: Entity<SettingsGroup>,
) -> Result<(), FrameworkError> {
    mark_group_edges(context, group)
}

fn mark_group_edges(
    context: &mut AppContext,
    group: Entity<SettingsGroup>,
) -> Result<(), FrameworkError> {
    let mut members = Vec::new();
    let mut containers = Vec::new();
    group_members(context, group.stable_id(), &mut members, &mut containers);
    // Rows inside a list or a conditional block hide on their container,
    // not on the group, so the group watches those containers too.
    cx_watch_child_structures(context, group.stable_id(), &containers);

    let shown: Vec<StableNodeId> = members
        .iter()
        .filter(|(_, separator)| !separator)
        .map(|(id, _)| *id)
        .collect();
    let (first, last) = (shown.first().copied(), shown.last().copied());
    // A row under a shown member that is not a settings row rules its top
    // edge: a settings row's edge is lined whichever side the other content
    // is on (docs/guide/composition.md「分隔线」).
    let is_row = |id: StableNodeId| {
        context
            .read(Entity::<SettingsRow>::from_stable_id(id), |_| ())
            .is_ok()
    };
    let after_other: HashSet<StableNodeId> = shown
        .windows(2)
        .filter(|pair| !is_row(pair[0]) && is_row(pair[1]))
        .map(|pair| pair[1])
        .collect();
    for (index, &(id, separator)) in members.iter().enumerate() {
        if separator {
            let before = members[..index].iter().any(|(_, separator)| !separator);
            let after = members[index + 1..].iter().any(|(_, separator)| !separator);
            // Of two separators with nothing shown between them, the later
            // one stands.
            let next_is_separator = members
                .get(index + 1)
                .is_some_and(|(_, separator)| *separator);
            let hidden = !(before && after) || next_is_separator;
            let divider = Entity::<Divider>::from_stable_id(id);
            let current = context.read(divider, |divider| divider.style.layout.hidden);
            if current.is_ok_and(|current| current != hidden) {
                context.update_component(divider, |divider, _| {
                    divider.style.layout_mut().hidden = hidden;
                })?;
            }
            continue;
        }
        let row = Entity::<SettingsRow>::from_stable_id(id);
        let edges = (
            Some(id) == first,
            Some(id) == last,
            after_other.contains(&id),
        );
        let current = context.read(row, |row| {
            (row.first_in_group, row.last_in_group, row.rule_above)
        });
        if current.is_ok_and(|current| current != edges) {
            context.update_component(row, |row, _| {
                (row.first_in_group, row.last_in_group, row.rule_above) = edges;
            })?;
        }
    }
    hand_down_hint_placement(context, group.stable_id())
}

/// Whether `id` is a [`SettingsGroup`] or a [`SettingsCard`], and what
/// placement it sets when it is.
fn hint_scope(context: &AppContext, id: StableNodeId) -> Option<Option<HintPlacement>> {
    context
        .read(Entity::<SettingsGroup>::from_stable_id(id), |group| {
            group.hint_placement
        })
        .or_else(|_| {
            context.read(Entity::<SettingsCard>::from_stable_id(id), |card| {
                card.hint_placement
            })
        })
        .ok()
}

/// The placement the nearest group or card above `id` that sets one gives.
fn inherited_hint_placement(context: &AppContext, id: StableNodeId) -> Option<HintPlacement> {
    let mut node = context.world().parent_id(id);
    while let Some(parent) = node {
        if let Some(Some(placement)) = hint_scope(context, parent) {
            return Some(placement);
        }
        node = context.world().parent_id(parent);
    }
    None
}

/// Write the placement `row`'s containers give it. While a view is being
/// built the row may not stand in its container yet: it is looked at once
/// the build is done.
pub(crate) fn resolve_row_hint_placement(
    context: &mut AppContext,
    row: StableNodeId,
) -> Result<(), FrameworkError> {
    if cx_defer_post_flush(context, row, resolve_row_hint_placement_now) {
        return Ok(());
    }
    resolve_row_hint_placement_now(context, row)
}

pub(crate) fn resolve_row_hint_placement_now(
    context: &mut AppContext,
    row: StableNodeId,
) -> Result<(), FrameworkError> {
    let inherited = inherited_hint_placement(context, row);
    let row = Entity::<SettingsRow>::from_stable_id(row);
    if context.read(row, |row| row.inherited_hint_placement != inherited)? {
        context.update_component(row, |row, _| row.inherited_hint_placement = inherited)?;
    }
    Ok(())
}

/// The rows under `node` that take their placement from it: every
/// [`SettingsRow`] below it, through any container, except under a group or
/// card that sets a placement of its own.
fn scope_rows(context: &AppContext, node: StableNodeId, rows: &mut Vec<StableNodeId>) {
    let Some(snapshot) = context.world().node(node) else {
        return;
    };
    for child in snapshot.children {
        if context
            .read(Entity::<SettingsRow>::from_stable_id(child), |_| ())
            .is_ok()
        {
            rows.push(child);
        } else if !matches!(hint_scope(context, child), Some(Some(_))) {
            scope_rows(context, child, rows);
        }
    }
}

/// Hand a group or card's hint placement down to every [`SettingsRow`] in
/// scope. Individual rows diff-check `inherited_hint_placement` before writing.
fn hand_down_hint_placement(
    context: &mut AppContext,
    scope: StableNodeId,
) -> Result<(), FrameworkError> {
    let mut rows = Vec::new();
    scope_rows(context, scope, &mut rows);
    for row in rows {
        resolve_row_hint_placement(context, row)?;
    }
    Ok(())
}

fn sync_settings_card(
    context: &mut AppContext,
    card: Entity<SettingsCard>,
) -> Result<(), FrameworkError> {
    hand_down_hint_placement(context, card.stable_id())
}

const COLLAPSIBLE_HEADER_GAP: f32 = nana_ui_core::space::MD;
const COLLAPSIBLE_BODY_GAP: f32 = nana_ui_core::space::XL;

/// How a [`SettingsCollapsibleCard`]'s header is framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CollapsibleHeaderChrome {
    /// Header shares the card's surface and inset padding (`Default`).
    #[default]
    Plain,
    /// Header is a full-bleed [`SemanticColorRole::Header`] band at the top
    /// of the card with top radii + bottom divider when expanded, full radii
    /// when collapsed, and height following theme `ControlSize` density.
    Band,
}

/// Where a [`SettingsCollapsibleCard`] places its disclosure chevron in the header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DisclosurePlacement {
    /// Chevron at the end of the header, after `summary` and `accessory` (`Default`).
    #[default]
    Trailing,
    /// Chevron at the start of the header, before `summary` and `accessory`.
    Leading,
}

/// Controlled collapse. Header is keyboard-activatable; values stay host-owned.
#[derive(Debug, Clone, PartialEq)]
pub struct SettingsCollapsibleCard {
    pub summary: Option<StableNodeId>,
    pub details: Option<StableNodeId>,
    pub accessory: Option<StableNodeId>,
    pub(crate) header: Option<StableNodeId>,
    pub(crate) disclosure: Option<StableNodeId>,
    pub(crate) divider: Option<StableNodeId>,
    pub(crate) body: Option<StableNodeId>,
    pub expanded: bool,
    pub disabled: bool,
    pub header_chrome: CollapsibleHeaderChrome,
    pub disclosure_placement: DisclosurePlacement,
    pub highlighted: bool,
    pub accessible_name: Option<Arc<str>>,
    pub size: ControlSize,
    pub style: NodeStyle,
}

impl SettingsCollapsibleCard {
    pub fn new(expanded: bool) -> Self {
        Self {
            summary: None,
            details: None,
            accessory: None,
            header: None,
            disclosure: None,
            divider: None,
            body: None,
            expanded,
            disabled: false,
            header_chrome: CollapsibleHeaderChrome::default(),
            disclosure_placement: DisclosurePlacement::default(),
            highlighted: false,
            accessible_name: None,
            size: ControlSize::Small,
            style: NodeStyle::default(),
        }
    }

    pub fn summary(mut self, summary: StableNodeId) -> Self {
        self.summary = Some(summary);
        self
    }

    pub fn details(mut self, details: StableNodeId) -> Self {
        self.details = Some(details);
        self
    }

    pub fn accessory(mut self, accessory: StableNodeId) -> Self {
        self.accessory = Some(accessory);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    /// Frame the header as [`CollapsibleHeaderChrome::Plain`] or [`CollapsibleHeaderChrome::Band`].
    pub fn header_chrome(mut self, chrome: CollapsibleHeaderChrome) -> Self {
        self.header_chrome = chrome;
        self
    }

    /// Place the disclosure chevron [`DisclosurePlacement::Trailing`] or [`DisclosurePlacement::Leading`].
    pub fn disclosure_placement(mut self, placement: DisclosurePlacement) -> Self {
        self.disclosure_placement = placement;
        self
    }

    /// Highlight the card's constant-footprint border ring without shifting layout.
    pub fn highlighted(mut self, highlighted: bool) -> Self {
        self.highlighted = highlighted;
        self
    }

    /// Set the accessible name synced to the container's AccessKit state. An empty name clears it.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    /// Control density tier for the disclosure chevron and `Band` header height.
    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn card(&self) -> Card {
        let mut card = Card::new().kind(CardKind::Surface);
        card.accessible_name = self.accessible_name.clone();
        card.accessible_role = Some(AccessibilityRole::Button);
        let mut style = self.style.clone();
        if style.radius_tier().is_none() && style.layout.border_radius.is_none() {
            style.set_radius(Some(nana_ui_core::RadiusTier::Md));
        }
        match self.header_chrome {
            CollapsibleHeaderChrome::Plain => {
                if style.surface_padding_step().is_none() && style.layout.padding.is_none() {
                    style.set_surface_padding(Some(nana_ui_core::SurfacePadding::Panel));
                }
            }
            CollapsibleHeaderChrome::Band => {
                style.set_surface_padding(None);
            }
        }
        if style.border_role().is_none() {
            let resting_border = style
                .background_role()
                .unwrap_or(SemanticColorRole::Surface);
            style.set_border(Some(if self.highlighted {
                SemanticColorRole::Accent
            } else {
                resting_border
            }));
        }
        {
            let layout = Arc::make_mut(&mut style.layout);
            if self.header_chrome == CollapsibleHeaderChrome::Band {
                layout.padding = Some(LengthSpec::Px(0.0));
                layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
                layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
            }
            layout.width.get_or_insert(LengthSpec::Fill);
            layout.direction.get_or_insert(FlexDirection::Column);
            if layout.gap.is_none() {
                match self.header_chrome {
                    CollapsibleHeaderChrome::Plain => {
                        layout.gap = Some(LengthSpec::Px(COLLAPSIBLE_BODY_GAP));
                        layout.theme.gap = Some(theme_intent::space(nana_ui_core::SpacingStep::Xl));
                    }
                    CollapsibleHeaderChrome::Band => {
                        layout.gap = Some(LengthSpec::Px(0.0));
                        layout.theme.gap = None;
                    }
                }
            }
            // Constant-footprint border keeps zero layout shift when `highlighted` toggles.
            if layout.border_width.is_none() {
                layout.border_width = Some(nana_ui_core::HAIRLINE);
            }
        }
        if style.interaction == InteractionStyle::default().into() {
            style.interaction = if self.disabled {
                InteractionStyle {
                    disabled: SemanticPaint {
                        foreground: Some(SemanticColorRole::Faint),
                        ..SemanticPaint::default()
                    },
                    ..InteractionStyle::default()
                }
                .into()
            } else {
                InteractionStyle {
                    hovered: SemanticPaint {
                        background: Some(SemanticColorRole::Hover),
                        ..SemanticPaint::default()
                    },
                    pressed: SemanticPaint {
                        background: Some(SemanticColorRole::Active),
                        ..SemanticPaint::default()
                    },
                    focused: SemanticPaint::FOCUS_SURFACE,
                    ..InteractionStyle::default()
                }
                .into()
            };
        }
        card.style = style;
        card
    }
}

impl ComponentView for SettingsCollapsibleCard {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::SETTINGS_COLLAPSIBLE_CARD.type_id);

    const BEHAVIOR: TypeBehavior<Self> = TypeBehavior {
        activation: Some(Self::activate),
        slot_assembler: Some(Self::assemble),
        ..TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    /// Lays out and hides the summary and detail slots the application provides.
    const ALWAYS_REPROJECT: bool = true;

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-collapsible-card".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let card = self.card();
        card_project_visuals(&card, id, world, mutations);
        let effective_style = card_resolved_style(&card);
        project_common(
            id,
            world,
            mutations,
            &effective_style,
            InteractionState {
                pointer_events: !self.disabled,
                focusable: !self.disabled,
            },
            AccessibilityState {
                role: AccessibilityRole::Button,
                label: self.accessible_name.clone(),
                selected: Some(self.expanded),
                expanded: Some(self.expanded),
                disabled: self.disabled,
                ..AccessibilityState::default()
            },
        );
        self.project_slots(world, mutations);
    }
}

fn project_slots_hidden(
    id: StableNodeId,
    hidden: bool,
    world: &UiWorld,
    mutations: &mut MutationQueue,
) {
    let Some(current) = world.node_style(id) else {
        return;
    };
    if current.layout.hidden == hidden {
        return;
    }
    let mut style = current.clone();
    Arc::make_mut(&mut style.layout).hidden = hidden;
    mutations.set_style(id, style);
}

fn project_summary_slot(id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
    let Some(current) = world.node_style(id) else {
        return;
    };
    let layout = current.layout.as_ref();
    let needs_width = layout.width.is_none();
    let needs_grow = layout.flex_grow.is_none();
    let needs_color = current.foreground_role() != Some(SemanticColorRole::Text);
    if !needs_width && !needs_grow && !needs_color {
        return;
    }
    let mut style = current.clone();
    if needs_color {
        style.set_foreground(Some(SemanticColorRole::Text));
    }
    let layout = Arc::make_mut(&mut style.layout);
    if needs_width {
        layout.width = Some(LengthSpec::Fill);
    }
    if needs_grow {
        layout.flex_grow = Some(1.0);
    }
    mutations.set_style(id, style);
}

fn disclosure_icon_kind(expanded: bool) -> Icon {
    if expanded {
        Icons::ChevronDown
    } else {
        Icons::ChevronRight
    }
}

impl SettingsCollapsibleCard {
    fn corner_tier(&self) -> nana_ui_core::RadiusTier {
        self.style
            .radius_tier()
            .unwrap_or(nana_ui_core::RadiusTier::Md)
    }

    fn project_slots(&self, world: &UiWorld, mutations: &mut MutationQueue) {
        if let Some(header) = self.header {
            SettingsCollapsibleHeader {
                chrome: self.header_chrome,
                expanded: self.expanded,
                size: self.size,
                corner: self.corner_tier(),
            }
            .project(header, world, mutations);
        }
        if let Some(summary) = self.summary {
            project_summary_slot(summary, world, mutations);
        }
        if let Some(disclosure) = self.disclosure {
            SettingsDisclosure {
                expanded: self.expanded,
                size: self.size,
            }
            .project(disclosure, world, mutations);
        }
        if let Some(divider) = self.divider {
            SettingsCollapsibleDivider {
                hidden: self.header_chrome == CollapsibleHeaderChrome::Band || !self.expanded,
            }
            .project(divider, world, mutations);
        }
        if let Some(body) = self.body {
            SettingsCollapsibleBody {
                hidden: !self.expanded,
            }
            .project(body, world, mutations);
        }
        if let Some(details) = self.details {
            project_slots_hidden(details, !self.expanded, world, mutations);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SettingsCollapsibleHeader {
    chrome: CollapsibleHeaderChrome,
    expanded: bool,
    size: ControlSize,
    corner: nana_ui_core::RadiusTier,
}

impl SettingsCollapsibleHeader {
    fn style(&self) -> NodeStyle {
        let mut style = NodeStyle::default();
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Row);
        layout.align_items = AlignSpec::Center;
        layout.width = Some(LengthSpec::Fill);
        layout.gap = Some(LengthSpec::Px(COLLAPSIBLE_HEADER_GAP));
        layout.theme.gap = Some(theme_intent::space(nana_ui_core::SpacingStep::Md));
        if self.chrome == CollapsibleHeaderChrome::Band {
            style.set_background(Some(SemanticColorRole::Header));
            style.set_surface_padding(Some(nana_ui_core::SurfacePadding::PanelX));
            style.set_control_height(Some(nana_ui_core::ControlHeight::Min(self.size)));
            let corner = Some(self.corner);
            style.set_corner_radii(Some(if self.expanded {
                [corner, corner, None, None]
            } else {
                [corner; 4]
            }));
            style.set_border(self.expanded.then_some(SemanticColorRole::BorderSoft));
            let layout = Arc::make_mut(&mut style.layout);
            layout.border_width = Some(0.0);
            layout.border_sides.bottom_width = self.expanded.then_some(nana_ui_core::HAIRLINE);
            layout.theme.border_bottom_width = self.expanded.then(|| {
                nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into()
            });
        }
        style
    }
}

impl ComponentView for SettingsCollapsibleHeader {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-collapsible-header".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style(),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SettingsCollapsibleBody {
    hidden: bool,
}

impl SettingsCollapsibleBody {
    fn style(&self) -> NodeStyle {
        let mut style = NodeStyle::default();
        style.set_surface_padding(Some(nana_ui_core::SurfacePadding::Panel));
        let layout = Arc::make_mut(&mut style.layout);
        layout.direction = Some(FlexDirection::Column);
        layout.width = Some(LengthSpec::Fill);
        layout.flex_grow = Some(1.0);
        layout.flex_shrink = Some(1.0);
        layout.min_width = Some(LengthSpec::Px(0.0));
        layout.min_height = Some(LengthSpec::Px(0.0));
        layout.hidden = self.hidden;
        style
    }
}

impl ComponentView for SettingsCollapsibleBody {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-collapsible-body".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style(),
            InteractionState {
                pointer_events: !self.hidden,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct SettingsCollapsibleDivider {
    hidden: bool,
}

impl SettingsCollapsibleDivider {
    fn style(&self) -> NodeStyle {
        let mut style = NodeStyle::default();
        style.set_background(Some(SemanticColorRole::BorderSoft));
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Fill);
        layout.height = Some(LengthSpec::Px(nana_ui_core::HAIRLINE));
        layout.min_height = Some(LengthSpec::Px(nana_ui_core::HAIRLINE));
        let extent = nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline);
        layout.theme.height = Some(extent.into());
        layout.theme.min_height = Some(extent.into());
        layout.hidden = self.hidden;
        style
    }
}

impl ComponentView for SettingsCollapsibleDivider {
    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-collapsible-divider".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_common(
            id,
            world,
            mutations,
            &self.style(),
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual chevron only. Activation stays on the card so accessory controls
/// remain independently interactive.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SettingsDisclosure {
    expanded: bool,
    size: ControlSize,
}

impl ComponentView for SettingsDisclosure {
    fn wants_metrics_reproject() -> bool {
        true
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "settings-disclosure".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let visual = IconVisual {
            icon: disclosure_icon_kind(self.expanded),
            size: nana_ui_runtime::__framework::world_node_theme(world, id)
                .typography()
                .line,
            tooltip: None,
        };
        if nana_ui_runtime::__framework::world_widget_visual_as::<IconVisual>(world, id)
            != Some(&visual)
        {
            mutations.set_widget_visual(id, Some(visual));
        }
        let mut style = NodeStyle::default();
        style.set_foreground(Some(SemanticColorRole::Muted));
        style.set_square(Some(nana_ui_core::SquareSize::Control(self.size)));
        style.set_control_height(Some(nana_ui_core::ControlHeight::Exact(self.size)));
        {
            let layout = Arc::make_mut(&mut style.layout);
            layout.aspect_ratio = Some(1.0);
            layout.flex_grow = Some(0.0);
            layout.flex_shrink = Some(0.0);
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Generic,
                selected: Some(self.expanded),
                ..AccessibilityState::default()
            },
        );
    }
}

impl SettingsCollapsibleCard {
    pub fn activate(cx: &mut AppContext, entity: Entity<Self>) -> Result<bool, FrameworkError> {
        if cx.read(entity, |card| card.disabled)? {
            return Ok(false);
        }
        cx.update_component(entity, |card, vcx| {
            card.expanded = !card.expanded;
            vcx.emit(ToggleChanged {
                checked: card.expanded,
            });
        })?;
        Ok(true)
    }

    pub fn assemble(cx: &mut AppContext, card: Entity<Self>) -> Result<bool, FrameworkError> {
        let document = document_of(cx, card.stable_id())?;
        let snapshot = cx.read(card, |card| {
            (
                card.summary,
                card.details,
                card.accessory,
                card.header,
                card.disclosure,
                card.divider,
                card.body,
                card.expanded,
                card.header_chrome,
                card.disclosure_placement,
                card.size,
                card.corner_tier(),
            )
        })?;
        let (
            summary,
            details,
            accessory,
            header,
            disclosure,
            divider,
            body,
            expanded,
            header_chrome,
            disclosure_placement,
            size,
            corner,
        ) = snapshot;
        let header = if let Some(id) = header {
            let entity = Entity::<SettingsCollapsibleHeader>::from_stable_id(id);
            let stale = cx.read(entity, |h| {
                h.chrome != header_chrome
                    || h.expanded != expanded
                    || h.size != size
                    || h.corner != corner
            })?;
            if stale {
                cx.update_component(entity, |h, _| {
                    h.chrome = header_chrome;
                    h.expanded = expanded;
                    h.size = size;
                    h.corner = corner;
                })?;
            }
            entity
        } else {
            cx.create_detached_component(
                document,
                SettingsCollapsibleHeader {
                    chrome: header_chrome,
                    expanded,
                    size,
                    corner,
                },
            )?
        };
        let disclosure = if let Some(id) = disclosure {
            let entity = Entity::<SettingsDisclosure>::from_stable_id(id);
            if cx.read(entity, |mark| {
                mark.expanded != expanded || mark.size != size
            })? {
                cx.update_component(entity, |mark, _| {
                    mark.expanded = expanded;
                    mark.size = size;
                })?;
            }
            entity
        } else {
            cx.create_detached_component(document, SettingsDisclosure { expanded, size })?
        };
        let mut stale_nodes = Vec::new();
        let next_divider = match header_chrome {
            CollapsibleHeaderChrome::Plain => {
                let entity = if let Some(id) = divider {
                    let entity = Entity::<SettingsCollapsibleDivider>::from_stable_id(id);
                    if cx.read(entity, |mark| mark.hidden != !expanded)? {
                        cx.update_component(entity, |mark, _| {
                            mark.hidden = !expanded;
                        })?;
                    }
                    entity
                } else {
                    cx.create_detached_component(
                        document,
                        SettingsCollapsibleDivider { hidden: !expanded },
                    )?
                };
                Some(entity)
            }
            CollapsibleHeaderChrome::Band => {
                if let Some(id) = divider {
                    stale_nodes.push(id);
                }
                None
            }
        };
        let next_body = match (header_chrome, details) {
            (CollapsibleHeaderChrome::Band, Some(details)) => {
                let entity = if let Some(id) = body {
                    let entity = Entity::<SettingsCollapsibleBody>::from_stable_id(id);
                    if cx.read(entity, |b| b.hidden != !expanded)? {
                        cx.update_component(entity, |b, _| {
                            b.hidden = !expanded;
                        })?;
                    }
                    entity
                } else {
                    cx.create_detached_component(
                        document,
                        SettingsCollapsibleBody { hidden: !expanded },
                    )?
                };
                reconcile_children(cx, entity, &[details])?;
                Some(entity)
            }
            _ => {
                if let Some(id) = body {
                    stale_nodes.push(id);
                }
                None
            }
        };

        let mut header_children = Vec::new();
        if disclosure_placement == DisclosurePlacement::Leading {
            header_children.push(disclosure.stable_id());
        }
        if let Some(summary) = summary {
            header_children.push(summary);
        }
        if let Some(accessory) = accessory {
            header_children.push(accessory);
        }
        if disclosure_placement == DisclosurePlacement::Trailing {
            header_children.push(disclosure.stable_id());
        }
        reconcile_children(cx, header, &header_children)?;

        let next_divider_id = next_divider.map(|e| e.stable_id());
        let next_body_id = next_body.map(|e| e.stable_id());
        let slots_changed = cx.read(card, |card| {
            card.header != Some(header.stable_id())
                || card.disclosure != Some(disclosure.stable_id())
                || card.divider != next_divider_id
                || card.body != next_body_id
        })?;
        if slots_changed {
            cx.update_component(card, |card, _| {
                card.header = Some(header.stable_id());
                card.disclosure = Some(disclosure.stable_id());
                card.divider = next_divider_id;
                card.body = next_body_id;
            })?;
        }
        let mut ordered = vec![header.stable_id()];
        match header_chrome {
            CollapsibleHeaderChrome::Plain => {
                if let Some(divider) = next_divider_id {
                    ordered.push(divider);
                }
                if let Some(details) = details {
                    ordered.push(details);
                }
            }
            CollapsibleHeaderChrome::Band => {
                if let Some(body) = next_body_id {
                    ordered.push(body);
                }
            }
        }
        let changed = reconcile_children(cx, card, &ordered)?;
        if !stale_nodes.is_empty() {
            let mut mutations = MutationQueue::new();
            for id in stale_nodes {
                if cx.world().contains(id) {
                    mutations.despawn_subtree(id);
                }
            }
            cx.commit_mutations(mutations)?;
        }
        Ok(changed)
    }
}
