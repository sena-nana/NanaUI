use std::sync::Arc;

use crate::Icons;
use nana_ui_core::{
    AnchoredMenuPlacement, ControlSize, Icon, LengthSpec, LineHeightSpec, PositionSpec,
    SemanticColorRole, SemanticPalette, ThemeMetrics, icon_y_on_text_glyph_center,
};

use crate::popover::{menu_surface_style, project_anchored_menu};
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentElevation, ComponentImage,
    ComponentTextRegion, ComputedStyle, Entity, InteractionState, InteractionStyle, LayoutBox,
    MenuSurfaceGeometry, MenuSurfaceKind, MenuSurfaceVisual, MutationQueue, NodeKind, NodeStyle,
    SelectMenuScroll, SelectOptionData, SemanticPaint, StableNodeId, TextContent, TextInputState,
    TextVerticalAlignment, TextureSlotName, UiWorld,
};

const MENU_WIDTH: f32 = crate::popover::ACTION_MENU_WIDTH;
use crate::popover::MENU_MIN_WIDTH;
const MENU_MIN_HEIGHT: f32 = nana_ui_core::ControlSize::Medium.height_in(nana_ui_core::UI_METRICS);

fn default_menu_padding() -> f32 {
    nana_ui_core::SpacingTokens::DEFAULT.resolve(nana_ui_core::MenuRecipe::DEFAULT.surface_padding)
}

/// Selectable row shared by action menus and context menus.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionMenuItem {
    pub label: Arc<str>,
    /// Canonical styled or mixed content. `None` uses the plain label.
    pub content: Option<Arc<crate::InlineContent>>,
    /// Spoken name when [`Self::label`] is ambiguous. Empty keeps the label.
    pub accessible_name: Arc<str>,
    pub hint: Option<Arc<str>>,
    /// Draw [`Self::hint`] as a tag. See [`Self::hint_fill`](fn@Self::hint_fill).
    pub hint_fill: Option<SemanticColorRole>,
    pub leading: Option<Icon>,
    /// A round host-texture picture in front of the label, in
    /// [`Self::leading`]'s place (it wins when both are set). See
    /// [`Self::leading_image`].
    pub leading_image: Option<TextureSlotName>,
    pub size: ControlSize,
    pub active: bool,
    pub danger: bool,
    pub disabled: bool,
    pub mark: crate::MenuItemMark,
    /// Choosing it leaves the menu it is in open: a row that changes what
    /// the menu shows (a level to step into, a switch whose state the menu
    /// keeps showing) instead of running a command and going away.
    pub keep_open: bool,
    pub style: NodeStyle,
}

impl ActionMenuItem {
    /// Text, spans and retained children share the label's content box.
    /// A plain value returns to the allocation-light string representation.
    pub fn content(mut self, content: impl Into<crate::InlineContent>) -> Self {
        let content = content.into().normalized();
        self.label = Arc::from(content.text());
        self.content = if matches!(content, crate::InlineContent::PlainText(_)) {
            None
        } else {
            Some(Arc::new(content))
        };
        self
    }
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn new(label: impl Into<Arc<str>>) -> Self {
        let size = ControlSize::Small;
        Self {
            label: label.into(),
            content: None,
            accessible_name: Arc::from(""),
            hint: None,
            hint_fill: None,
            leading: None,
            leading_image: None,
            size,
            active: false,
            danger: false,
            disabled: false,
            mark: crate::MenuItemMark::Command,
            keep_open: false,
            style: item_style(size),
        }
    }

    /// Speak `name` while the row still paints [`Self::label`].
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.accessible_name = name.into();
        self
    }

    /// Independent on/off. Projects as a checkbox, which exposes Toggle.
    pub fn check(mut self, on: bool) -> Self {
        self.mark = crate::MenuItemMark::Check(on);
        self
    }

    /// One of a mutually exclusive set. The current row projects as a radio.
    pub fn radio(mut self, current: bool) -> Self {
        self.mark = crate::MenuItemMark::Radio(current);
        self
    }

    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = hint.into();
        self.hint = (!hint.is_empty()).then_some(hint);
        self
    }

    /// Draw the hint as a tag: a pill of `role` behind it, at the row's end.
    /// For a hint that says what kind of thing the row names, such as
    /// "virtual" or "beta".
    pub fn hint_fill(mut self, role: SemanticColorRole) -> Self {
        self.hint_fill = Some(role);
        self
    }

    pub fn leading(mut self, leading: Icon) -> Self {
        self.leading = Some(leading);
        self
    }

    /// Show the host texture `slot` as a round picture in front of the label,
    /// the way an [`crate::Avatar`] of that slot shows it, in place of
    /// [`Self::leading`]. It takes the row's text line: a little larger than
    /// an icon, so a face reads. An empty slot, or one the host has not
    /// registered, shows the placeholder circle and the label stays put.
    /// Decorative: the label names the item.
    pub fn leading_image(mut self, slot: impl Into<TextureSlotName>) -> Self {
        self.leading_image = Some(slot.into());
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self.style = item_style(size);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    /// Leave the menu open when this row is chosen; see
    /// [`Self::keep_open`](field@Self::keep_open).
    pub fn keep_open(mut self, keep_open: bool) -> Self {
        self.keep_open = keep_open;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    fn effective_style(&self, menu: &nana_ui_core::MenuRecipe) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(if self.disabled {
            menu.item_disabled_foreground
        } else if self.danger {
            menu.item_danger_foreground
        } else {
            menu.item_foreground
        }));
        style.set_background(if self.active && self.danger {
            Some(menu.item_danger_hover_background)
        } else if self.active {
            Some(menu.item_hover_background)
        } else {
            None
        });
        style.interaction.hovered.background = Some(if self.danger {
            menu.item_danger_hover_background
        } else {
            menu.item_hover_background
        });
        style.interaction.pressed.background = Some(if self.danger {
            menu.item_danger_pressed_background
        } else {
            menu.item_pressed_background
        });
        style.interaction.selected.background = style.background_role();
        Arc::make_mut(&mut style.layout).theme.font_weight =
            Some(nana_ui_core::ThemeToken::Weight(menu.item_label_weight).into());
        style
    }
}

impl crate::ComponentView for ActionMenuItem {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::ACTION_MENU_ITEM.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::activate_action_menu_item),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "action-menu-item".into(),
        }
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_MENU
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let label = self
            .content
            .as_deref()
            .map_or(&self.label, crate::InlineContent::shared_text);
        let visual = ActionMenuItemVisual {
            label: Arc::clone(label),
            hint: self.hint.clone(),
            hint_fill: self.hint_fill,
            icon: self.leading,
            image: self.leading_image.clone(),
            mark: self.mark,
            danger: self.danger,
            active: self.active,
            disabled: self.disabled,
            size: self.size,
        };
        if world.widget_visual_as::<ActionMenuItemVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        if !crate::world::inline_content::project_control_content(
            id,
            world,
            &self.label,
            self.content.as_deref(),
            mutations,
        ) && world.text(id) != Some(label.as_ref())
        {
            mutations.set_text(
                id,
                TextContent {
                    value: label.to_string().into(),
                },
            );
        }
        let spoken = menu_spoken_name(label, Some(&self.accessible_name));
        let menu_recipe = world.node_theme(id).recipes().menu();
        project_common(
            id,
            world,
            mutations,
            &self.effective_style(menu_recipe),
            InteractionState {
                pointer_events: !self.disabled,
                focusable: !self.disabled,
            },
            AccessibilityState {
                role: self.mark.role(),
                label: if self.content.is_some() && self.accessible_name.is_empty() {
                    None
                } else {
                    Some(spoken)
                },
                description: self.hint.clone(),
                disabled: self.disabled,
                checked: self.mark.checked(),
                selected: self.mark.selected(),
                ..AccessibilityState::default()
            },
        );
    }
}

/// An [`AnchoredActionMenu`] was closed by the framework: a press outside
/// it, Escape, another overlay of its host taking its place, or a command
/// in it being chosen. Its `open` is already `false`. Not emitted when the
/// application closes it by writing `open` itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnchoredMenuDismissed;

/// Viewport-level menu surface pinned to a logical anchor: a pointer menu
/// built from components. Its children are the menu, laid out in a column,
/// and may be anything: [`ActionMenuItem`] commands, a `Divider`, a header
/// of the application's own rows, a scroll view, a text field.
///
/// Under an `OverlayHost` and opened with `AppContext::activate_overlay` it
/// is a menu overlay like `ContextMenu`: it takes the pointer, a press
/// outside it or Escape closes it, Tab stays inside it, and the arrow keys,
/// Home and End walk its focus stops in order whatever they are. Choosing
/// an [`ActionMenuItem`] in it closes it, unless the item is
/// [`ActionMenuItem::keep_open`]; other controls in it leave it open. When
/// the framework closes it, it writes `open = false` and emits
/// [`AnchoredMenuDismissed`].
#[derive(Debug, Clone, PartialEq)]
pub struct AnchoredActionMenu {
    pub open: bool,
    pub x: f32,
    pub y: f32,
    pub placement: AnchoredMenuPlacement,
    pub width: f32,
    pub height: f32,
    /// Size the menu to its widest row instead of [`Self::width`]. See
    /// [`Self::fit_content`](fn@Self::fit_content).
    pub fit_content: bool,
    /// What closes the menu besides a press outside it, Escape and a
    /// choice. See [`Self::dismiss_on`](fn@Self::dismiss_on).
    pub dismiss_on: MenuDismissOn,
    pub overlay_mount: nana_ui_core::OverlayMount,
    pub style: NodeStyle,
}

/// What puts an open pointer menu away because its anchor no longer points
/// at what it was opened on. Nothing does by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct MenuDismissOn {
    /// Something scrolled that is not in the menu.
    pub scroll: bool,
    /// The window changed its logical size.
    pub resize: bool,
    /// The window lost the keyboard focus.
    pub blur: bool,
}

impl MenuDismissOn {
    pub const NONE: Self = Self {
        scroll: false,
        resize: false,
        blur: false,
    };
    /// As desktop context menus go: scrolling, resizing and leaving the
    /// window all close it.
    pub const ALL: Self = Self {
        scroll: true,
        resize: true,
        blur: true,
    };
}

impl AnchoredActionMenu {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn new(x: f32, y: f32) -> Self {
        let mut menu = Self {
            open: true,
            x,
            y,
            placement: AnchoredMenuPlacement::BottomStart,
            width: MENU_WIDTH,
            height: 0.0,
            fit_content: false,
            dismiss_on: MenuDismissOn::NONE,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            style: menu_surface_style(MENU_WIDTH, default_menu_padding()),
        };
        menu.apply_anchor();
        menu
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    /// Make the menu as wide as its widest row needs (icon, label, hint and
    /// check column), never narrower than the smallest menu and never wider
    /// than the window. The width of [`Self::menu_size`] is ignored while
    /// set.
    pub fn fit_content(mut self, fit: bool) -> Self {
        self.fit_content = fit;
        self
    }

    /// Close the menu when any of `dismiss_on` happens, as a press outside
    /// it does: `open` goes `false` and [`AnchoredMenuDismissed`] is
    /// emitted. A scroll inside the menu does not count.
    pub fn dismiss_on(mut self, dismiss_on: MenuDismissOn) -> Self {
        self.dismiss_on = dismiss_on;
        self
    }

    pub fn placement(mut self, placement: AnchoredMenuPlacement) -> Self {
        self.placement = placement;
        self.apply_anchor();
        self
    }

    /// Set where the floating menu surface mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    pub fn menu_size(mut self, width: f32, height: f32) -> Self {
        self.width = width.max(MENU_MIN_WIDTH);
        self.height = if height >= MENU_MIN_HEIGHT {
            height
        } else {
            0.0
        };
        let layout = Arc::make_mut(&mut self.style.layout);
        layout.width = Some(LengthSpec::Px(self.width));
        if self.height > 0.0 {
            layout.height = Some(LengthSpec::Px(self.height));
        } else {
            layout.height = None;
        }
        self.apply_anchor();
        self
    }

    /// Keep the surface inside `viewport` (met with the window). Layout
    /// places it there at the size it measures.
    pub fn place_in(&mut self, viewport: LayoutBox) {
        self.apply_anchor();
        let layout = Arc::make_mut(&mut self.style.layout);
        if let Some(anchor) = layout.anchor.as_mut() {
            Arc::make_mut(anchor).room = Some(layout_box_array(viewport));
        }
    }

    /// Hang the surface from `(x, y)`: layout flips it to the other side of
    /// the point and keeps it in the window (and in the room
    /// [`Self::place_in`] gave, which this keeps).
    pub(crate) fn apply_anchor(&mut self) {
        let layout = Arc::make_mut(&mut self.style.layout);
        let room = layout.anchor.as_deref().and_then(|anchor| anchor.room);
        layout.position = PositionSpec::Fixed;
        layout.offset_left = None;
        layout.offset_top = None;
        layout.anchor = Some(Arc::new(nana_ui_core::AnchorSpec {
            room,
            cap: true,
            ..nana_ui_core::AnchorSpec::point(self.x, self.y, self.placement)
        }));
        layout.height = (self.height > 0.0).then_some(LengthSpec::Px(self.height));
    }
}

static ANCHORED_MENU_OVERLAY: crate::framework::OverlayBehavior =
    crate::framework::OverlayBehavior {
        note_anchored_menu_dismissed: Some(AppContext::note_anchored_menu_dismissed),
        ..crate::framework::OverlayBehavior::EMPTY
    };

impl crate::ComponentView for AnchoredActionMenu {
    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_open_menu_navigator(|cx, doc, key, _| {
                cx.navigate_open_anchored_menu(doc, key)
            });
        }),
        assembler: Some(|cx, id| cx.assemble_anchored_menu_scroll(id)),
        slot_assembler: Some(|cx, id| cx.assemble_anchored_menu_scroll(id)),
        lifecycle: Some(crate::AppContext::settle_anchored_menu),
        overlay: Some(&ANCHORED_MENU_OVERLAY),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "anchored-action-menu".into(),
        }
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    /// Items attach and detach under the open menu (`each`/`when` or slot
    /// updates), so the scroll container slot reprojects when they change.
    fn wants_child_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_MENU
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let fitted = self.fit_content.then(|| {
            let mut style = self.style.clone();
            let layout = Arc::make_mut(&mut style.layout);
            layout.width = Some(LengthSpec::MaxContent);
            layout.max_width = layout.max_width.or(Some(LengthSpec::Percent(100.0)));
            style
        });
        project_anchored_menu(
            id,
            world,
            mutations,
            MenuSurfaceKind::ActionMenu,
            fitted.as_ref().unwrap_or(&self.style),
            self.open,
            self.overlay_mount,
            "menu",
        );
    }
}

/// A context-menu row, or a select field's option, is known by its value:
/// the same command keeps its accessibility node while a search filters the
/// rows around it.
pub(crate) fn menu_item_key(value: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenuItem {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub content: Option<Arc<crate::InlineContent>>,
    /// Spoken name when [`Self::label`] is too short to stand alone.
    pub accessible_name: Option<Arc<str>>,
    pub hint: Option<Arc<str>>,
    pub icon: Option<Icon>,
    /// A round host-texture picture in front of the label, in
    /// [`Self::icon`]'s place (it wins when both are set). See
    /// [`Self::image`].
    pub image: Option<TextureSlotName>,
    pub disabled: bool,
    pub danger: bool,
    pub mark: crate::MenuItemMark,
}

impl ContextMenuItem {
    pub fn new(value: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            content: None,
            accessible_name: None,
            hint: None,
            icon: None,
            image: None,
            disabled: false,
            danger: false,
            mark: crate::MenuItemMark::Command,
        }
    }

    /// Speak `name` while the row still paints [`Self::label`].
    pub fn named(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    /// Fill-colour spans over the label; see [`crate::SelectOptionData::content`].
    pub fn content(mut self, content: impl Into<crate::InlineContent>) -> Self {
        (self.label, self.content) = crate::select::option_content(content.into());
        self
    }

    /// Independent on/off. Projects as a checkbox, which exposes Toggle.
    pub fn check(mut self, on: bool) -> Self {
        self.mark = crate::MenuItemMark::Check(on);
        self
    }

    /// One of a mutually exclusive set. The current row projects as a radio
    /// button, which exposes SelectionItem.
    pub fn radio(mut self, current: bool) -> Self {
        self.mark = crate::MenuItemMark::Radio(current);
        self
    }

    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = hint.into();
        self.hint = (!hint.is_empty()).then_some(hint);
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Show the host texture `slot` as a round picture in front of the label,
    /// in place of [`Self::icon`]; see [`ActionMenuItem::leading_image`].
    pub fn image(mut self, slot: impl Into<TextureSlotName>) -> Self {
        self.image = Some(slot.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn danger(mut self, danger: bool) -> Self {
        self.danger = danger;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ContextMenuEvent {
    Select(Arc<str>),
    Search(Arc<str>),
    Dismiss,
}

/// Pointer-anchored menu. Slash-separated values (`parent/child`) are a tree;
/// [`Self::query_text`] filters the current level or matching leaves. Searchable
/// menus own a committed [`TextInputState`] for the filter field.
#[derive(Debug, Clone, PartialEq)]
pub struct ContextMenu {
    pub items: Vec<ContextMenuItem>,
    pub open: bool,
    pub anchor_x: f32,
    pub anchor_y: f32,
    pub highlighted: Option<usize>,
    pub width: f32,
    pub style: NodeStyle,
    pub active_path: Vec<Arc<str>>,
    pub searchable: bool,
    pub state: TextInputState,
    /// Bounds the surface is kept inside; `None` anchors verbatim.
    /// See [`Self::place_in`].
    pub viewport: Option<LayoutBox>,
    /// Visual mounting scope for the floating context menu (defaults to
    /// [`nana_ui_core::OverlayMount::NearestModal`]).
    pub overlay_mount: nana_ui_core::OverlayMount,
    /// Scroll offset, lane hover, and thumb drag state for overflowing items.
    pub scroll: SelectMenuScroll,
}

impl ContextMenu {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn new(anchor_x: f32, anchor_y: f32) -> Self {
        let mut menu = Self {
            items: Vec::new(),
            open: true,
            anchor_x,
            anchor_y,
            highlighted: None,
            width: MENU_WIDTH,
            style: menu_surface_style(MENU_WIDTH, default_menu_padding()),
            active_path: Vec::new(),
            searchable: false,
            state: TextInputState::new(""),
            viewport: None,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            scroll: SelectMenuScroll::default(),
        };
        menu.apply_anchor();
        menu
    }

    pub fn items(mut self, items: impl IntoIterator<Item = ContextMenuItem>) -> Self {
        self.items = items.into_iter().collect();
        self.apply_anchor();
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        if !open || open != self.open {
            self.scroll = SelectMenuScroll::default();
        }
        self.open = open;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(MENU_MIN_WIDTH);
        Arc::make_mut(&mut self.style.layout).width = Some(LengthSpec::Px(self.width));
        self
    }

    /// Set where the floating context menu mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    pub fn active_path(mut self, path: impl IntoIterator<Item = impl Into<Arc<str>>>) -> Self {
        self.active_path = path.into_iter().map(Into::into).collect();
        self.apply_anchor();
        self
    }

    pub fn query(mut self, query: impl Into<Arc<str>>) -> Self {
        let query = query.into();
        self.state = TextInputState::new(query.as_ref());
        self.scroll = SelectMenuScroll::default();
        self.apply_anchor();
        self
    }

    /// The current search text, owned by the retained text input state.
    pub fn query_text(&self) -> &str {
        self.state.value.as_str()
    }

    pub fn searchable(mut self, searchable: bool) -> Self {
        self.searchable = searchable;
        self.scroll = SelectMenuScroll::default();
        self.apply_anchor();
        self
    }

    pub fn set_query(&mut self, query: impl Into<Arc<str>>) {
        let query = query.into();
        self.state = TextInputState::new(query.as_ref());
        self.scroll = SelectMenuScroll::default();
        self.apply_anchor();
    }

    /// Rows at the current nested level, or matching leaves when `query` is set.
    pub fn visible_items(&self) -> Vec<ContextMenuItem> {
        if self.query_text().trim().is_empty() {
            self.current_level_items()
        } else {
            self.matching_leaves()
        }
    }

    /// Keep the surface inside `viewport` from now on. The bounds are retained,
    /// so filtering and drilling into a submenu — both of which re-anchor the
    /// surface as its row count changes — stay inside it too. Without this a
    /// pointer-anchored menu can lay out past the window with no way to reach
    /// its lower rows.
    pub fn place_in(&mut self, viewport: LayoutBox) {
        self.viewport = Some(viewport);
        self.apply_anchor();
    }

    pub fn select_index(&mut self, index: usize) -> Option<ContextMenuEvent> {
        let item = self.visible_items().get(index)?.clone();
        if item.disabled || !self.open {
            return None;
        }
        if self.has_descendants(&item.value) {
            self.active_path = value_segments(&item.value)
                .into_iter()
                .map(Arc::from)
                .collect();
            self.highlighted = None;
            self.scroll = SelectMenuScroll::default();
            self.apply_anchor();
            return None;
        }
        self.open = false;
        self.highlighted = None;
        self.active_path.clear();
        self.scroll = SelectMenuScroll::default();
        Some(ContextMenuEvent::Select(item.value))
    }

    /// Pop the current nested level. Returns `true` when the path changed.
    pub fn back(&mut self) -> bool {
        if self.active_path.pop().is_none() {
            return false;
        }
        self.highlighted = None;
        self.scroll = SelectMenuScroll::default();
        self.apply_anchor();
        true
    }

    pub fn dismiss(&mut self) {
        self.open = false;
        self.highlighted = None;
        self.active_path.clear();
        self.scroll = SelectMenuScroll::default();
    }

    /// Hang the menu from its point. Its height is not written here: the
    /// projection sizes it from the rows it shows against the installed
    /// theme ([`context_menu_height_in`]), every time it projects.
    pub(crate) fn apply_anchor(&mut self) {
        let anchor = self.anchor_spec();
        let layout = Arc::make_mut(&mut self.style.layout);
        layout.position = PositionSpec::Fixed;
        layout.offset_left = None;
        layout.offset_top = None;
        layout.anchor = Some(Arc::new(anchor));
    }

    /// Hung below and after the pointer; layout flips it above or before
    /// the pointer where only that side fits, and keeps it in the window and
    /// in [`Self::viewport`].
    fn anchor_spec(&self) -> nana_ui_core::AnchorSpec {
        nana_ui_core::AnchorSpec {
            room: self.viewport.map(layout_box_array),
            cap: true,
            ..nana_ui_core::AnchorSpec::point(
                self.anchor_x,
                self.anchor_y,
                AnchoredMenuPlacement::BottomStart,
            )
        }
    }

    fn current_level_items(&self) -> Vec<ContextMenuItem> {
        let prefix: Vec<&str> = self.active_path.iter().map(|part| part.as_ref()).collect();
        let mut level: Vec<(String, ContextMenuItem)> = Vec::new();
        for item in &self.items {
            let segments = value_segments(&item.value);
            if segments.len() <= prefix.len() || segments[..prefix.len()] != prefix {
                continue;
            }
            let next = segments[prefix.len()];
            let next_value = if prefix.is_empty() {
                next.to_string()
            } else {
                format!("{}/{next}", prefix.join("/"))
            };
            let is_exact = segments.len() == prefix.len() + 1;
            if let Some((_, existing)) = level.iter_mut().find(|(key, _)| key == &next_value) {
                if is_exact {
                    *existing = item.clone();
                }
            } else if is_exact {
                level.push((next_value, item.clone()));
            } else {
                level.push((
                    next_value.clone(),
                    ContextMenuItem::new(Arc::<str>::from(next_value), Arc::<str>::from(next)),
                ));
            }
        }
        level.into_iter().map(|(_, item)| item).collect()
    }

    fn matching_leaves(&self) -> Vec<ContextMenuItem> {
        self.items
            .iter()
            .filter(|item| {
                !self.has_descendants(&item.value) && item_matches_query(item, self.query_text())
            })
            .cloned()
            .collect()
    }

    fn has_descendants(&self, value: &str) -> bool {
        let prefix = value_segments(value);
        self.items.iter().any(|item| {
            let segments = value_segments(&item.value);
            segments.len() > prefix.len() && segments[..prefix.len()] == prefix
        })
    }
}

static CONTEXT_MENU_A11Y: crate::framework::A11yBehavior = crate::framework::A11yBehavior {
    activate_context_menu_index: Some(|cx, id, index| {
        cx.activate_context_menu_index(Entity::from_stable_id(id), index)
    }),
    focus_context_menu_index: Some(|cx, id, index| {
        cx.focus_context_menu_index(Entity::from_stable_id(id), index)
    }),
    ..crate::framework::A11yBehavior::EMPTY
};

static CONTEXT_MENU_OVERLAY: crate::framework::OverlayBehavior =
    crate::framework::OverlayBehavior {
        note_anchored_menu_dismissed: Some(AppContext::note_anchored_menu_dismissed),
        dismiss_context_menu: Some(|cx, id| cx.dismiss_context_menu(Entity::from_stable_id(id))),
        ..crate::framework::OverlayBehavior::EMPTY
    };

impl crate::ComponentView for ContextMenu {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::CONTEXT_MENU.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(|caps| {
            caps.add_open_menu_navigator(AppContext::navigate_open_context_menu);
        }),
        activation: Some(crate::AppContext::dismiss_context_menu),
        activate_at: Some(crate::AppContext::activate_context_menu_at),
        editable: Some(&crate::framework::Editable::<Self>::HOOKS),
        pointer: Some(&crate::framework::CONTEXT_MENU_POINTER),
        a11y: Some(&CONTEXT_MENU_A11Y),
        overlay: Some(&CONTEXT_MENU_OVERLAY),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "context-menu".into(),
        }
    }

    fn wants_metrics_reproject() -> bool {
        true
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_MENU
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let open = world.project_menu_presence(id, self.open, mutations);
        let rows: Arc<[SelectOptionData]> = self
            .visible_items()
            .into_iter()
            .map(|item| SelectOptionData {
                key: Some(menu_item_key(&item.value)),
                label: item.label,
                content: item.content,
                hint: item.hint,
                hint_fill: None,
                disabled: item.disabled,
                checked: item.mark.shows_mark(),
                icon: item.icon,
                image: item.image,
                accessible_name: item.accessible_name,
                mark: item.mark,
            })
            .collect();
        if world.overlay_mount(id) != Some(self.overlay_mount) {
            mutations.set_overlay_mount(id, Some(self.overlay_mount));
        }
        if open {
            let visual = MenuSurfaceVisual {
                kind: MenuSurfaceKind::ContextMenu,
                open: true,
                trigger: None,
                trigger_icon: None,
                trigger_trailing_icon: None,
                trigger_image: None,
                gap: 0.0,
                overlay: None,
                query: self.searchable.then(|| Arc::from(self.query_text())),
                rows,
                highlighted: self.highlighted,
                scroll: self.scroll,
            };
            if world.widget_visual_as::<MenuSurfaceVisual>(id) != Some(&visual) {
                mutations.set_widget_visual(id, Some(visual));
            }
        } else if world.widget_visual(id).is_some() {
            mutations.set_widget_visual::<MenuSurfaceVisual>(id, None);
        }
        if self.searchable && self.open {
            if world
                .text_input(id)
                .is_none_or(|current| current != self.state)
            {
                mutations.set_text_input(id, Some(self.state.clone()));
            }
        } else if world.text_input(id).is_some() {
            mutations.set_text_input(id, None);
        }
        let mut style = self.style.clone();
        {
            let node_theme = world.node_theme(id);
            crate::popover::apply_menu_surface_recipe(&mut style, node_theme);
            let layout = Arc::make_mut(&mut style.layout);
            layout.hidden = !open;
            let height = context_menu_height_in(
                self.visible_items().len(),
                self.searchable,
                node_theme.metrics(),
                node_theme,
            );
            layout.height = Some(LengthSpec::Px(height));
            // Placed by layout from the fields as they are now: an owner
            // that moved `anchor_x` / `anchor_y` directly needs no re-anchor.
            layout.offset_left = None;
            layout.offset_top = None;
            layout.anchor = Some(Arc::new(self.anchor_spec()));
        }
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: self.open,
                focusable: self.open && self.searchable,
            },
            AccessibilityState {
                role: AccessibilityRole::Menu,
                label: Some(Arc::from("context-menu")),
                hidden: !self.open,
                value: (self.searchable && !self.query_text().is_empty())
                    .then(|| Arc::from(self.query_text())),
                editable: self.searchable && self.open,
                ..AccessibilityState::default()
            },
        );
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn action_menu_item_geometry(
    bounds: LayoutBox,
    label: &Arc<str>,
    hint: Option<&Arc<str>>,
    icon: Option<Icon>,
    danger: bool,
    disabled: bool,
    size: ControlSize,
    style: &ComputedStyle,
    palette: &SemanticPalette,
    metrics: ThemeMetrics,
    measure: crate::text_width::ChromeTextMeasure<'_>,
) -> ActionMenuItemGeometry {
    action_menu_item_geometry_in(
        bounds,
        label,
        hint,
        icon,
        danger,
        disabled,
        size,
        style,
        palette,
        metrics,
        measure,
        nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Dark),
    )
}

#[cfg(test)]
pub(crate) fn context_menu_geometry(
    bounds: LayoutBox,
    query: Option<&Arc<str>>,
    rows: &[SelectOptionData],
    highlighted: Option<usize>,
    palette: &SemanticPalette,
    metrics: ThemeMetrics,
    search_placeholder: &Arc<str>,
) -> MenuSurfaceGeometry {
    let mut style_model = nana_ui_core::StyleModelRef::new(nana_ui_core::ThemeAppearance::Dark);
    style_model.palette = *palette;
    style_model.metrics = metrics;
    context_menu_geometry_in(
        bounds,
        query,
        rows,
        highlighted,
        SelectMenuScroll::default(),
        style_model,
        search_placeholder,
        crate::text_width::ChromeTextMeasure::ESTIMATE,
        nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Dark),
    )
}

/// Open visual contract attached to an [`ActionMenuItem`] node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionMenuItemVisual {
    pub label: Arc<str>,
    pub hint: Option<Arc<str>>,
    pub hint_fill: Option<SemanticColorRole>,
    pub icon: Option<Icon>,
    /// A round picture in the icon's place; see [`ActionMenuItem::leading_image`].
    pub image: Option<TextureSlotName>,
    /// Optional check/radio state projected visually with sibling alignment.
    pub mark: crate::MenuItemMark,
    pub danger: bool,
    pub active: bool,
    pub disabled: bool,
    pub size: ControlSize,
}

impl crate::ActionMenu {
    /// Configure a labelled dropdown trigger with a built-in chevron
    /// (`Icons::ChevronDown`).
    pub fn dropdown_trigger(mut self, label: impl Into<Arc<str>>) -> Self {
        self.popover =
            self.popover
                .trigger_tool(Icons::ChevronDown, label, nana_ui_core::ButtonKind::Menu);
        self.popover.compact_trigger = false;
        self
    }
}

/// Page-space or local geometry projected by [`ActionMenuItemVisual`].
#[derive(Debug, Clone, PartialEq)]
pub struct ActionMenuItemGeometry {
    pub icon: Option<(Icon, LayoutBox, [f32; 4])>,
    pub image: Option<ComponentImage>,
    pub label: ComponentTextRegion,
    pub hint: Option<ComponentTextRegion>,
    /// The pill behind a hint drawn as a tag, and its colour.
    pub hint_fill: Option<(LayoutBox, [f32; 4])>,
    pub background: Option<[f32; 4]>,
}

/// Whether `id` or any sibling [`ActionMenuItem`] under the same parent
/// reserves a leading check/radio column (items with `leading_image` place
/// their mark on the trailing edge instead).
fn sibling_reserves_check_column(
    id: StableNodeId,
    world: &UiWorld,
    own: crate::MenuItemMark,
    has_image: bool,
) -> bool {
    if !has_image && own.reserves_lane() {
        return true;
    }
    let Some(parent) = world.parent_id(id) else {
        return false;
    };
    let Some(node) = world.node(parent) else {
        return false;
    };
    node.children.iter().any(|&sibling| {
        world
            .widget_visual_as::<ActionMenuItemVisual>(sibling)
            .is_some_and(|visual| visual.image.is_none() && visual.mark.reserves_lane())
    })
}

impl ActionMenuItemVisual {
    fn check_column_reserve(&self, id: StableNodeId, world: &UiWorld) -> f32 {
        if self.image.is_none()
            && sibling_reserves_check_column(id, world, self.mark, self.image.is_some())
        {
            world.node_theme(id).typography().line
        } else {
            f32::default()
        }
    }

    fn trailing_mark_reserve(&self, id: StableNodeId, world: &UiWorld) -> f32 {
        if self.image.is_some() && self.mark.reserves_lane() {
            let theme = world.node_theme(id);
            self.size.text_size_in(theme.typography()) + theme.spacing().sm
        } else {
            f32::default()
        }
    }

    /// Bounds and styled checkmark region for the row's active
    /// [`crate::MenuItemMark`], if any.
    ///
    /// Placed in the shared leading check column for regular rows, or on the
    /// trailing edge when [`Self::image`] occupies the leading lane.
    pub fn mark_region(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        palette: &SemanticPalette,
        theme: &nana_ui_core::CompiledTheme,
    ) -> Option<ComponentTextRegion> {
        let _ = (id, world);
        if self.mark.checked() != Some(true) {
            return None;
        }
        let menu = theme.recipes().menu();
        let select = theme.recipes().select();
        let opacity = theme.style_model().opacity;
        let color = palette
            .get_in(
                if self.disabled {
                    menu.item_disabled_foreground
                } else if self.danger {
                    menu.item_danger_foreground
                } else {
                    menu.item_icon
                },
                opacity,
            )
            .as_rgba_array();
        let glyph_size = self.size.text_size_in(theme.typography());
        let padding_x = self.size.padding_x_in(theme.metrics());
        let lane = theme.typography().line;
        let x = if self.image.is_some() {
            (bounds.x + bounds.width - padding_x - lane).max(bounds.x)
        } else {
            bounds.x + padding_x
        };
        Some(ComponentTextRegion {
            bounds: LayoutBox {
                x,
                y: bounds.y,
                width: lane,
                height: bounds.height,
            },
            content: crate::TextValue::from("✓"),
            color: Some(color.into()),
            font_size: glyph_size,
            font_weight: Some(select.checkmark_weight),
        })
    }

    pub(crate) fn content_parts_for(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
    ) -> crate::layout_engine::parts::ContentParts {
        let node_theme = world.node_theme(id);
        let check_reserve = self.check_column_reserve(id, world);
        let trailing_reserve = self.trailing_mark_reserve(id, world);
        let inner = LayoutBox {
            x: bounds.x + check_reserve,
            y: bounds.y,
            width: (bounds.width - check_reserve - trailing_reserve).max(f32::default()),
            height: bounds.height,
        };
        // A picture takes the icon's lane, a line box across.
        let leading = if self.image.is_some() {
            Some(row_image_size(self.size, node_theme.typography()))
        } else {
            self.icon
                .map(|_| self.size.text_size_in(node_theme.typography()))
        };
        menu_content_parts(
            inner,
            self.size.padding_x_in(node_theme.metrics()),
            node_theme.spacing().md,
            leading,
            self.hint.as_ref().map(|hint| {
                let text =
                    world
                        .chrome_text_measure(id)
                        .width(hint, node_theme.typography().hint, None);
                text + 2.0 * self.hint_fill.map_or(0.0, |_| node_theme.spacing().sm)
            }),
        )
    }

    pub(crate) fn geometry_from_parts(
        &self,
        style: &ComputedStyle,
        palette: &SemanticPalette,
        theme: &nana_ui_core::CompiledTheme,
        parts: &crate::layout_engine::parts::ContentParts,
    ) -> ActionMenuItemGeometry {
        action_menu_item_geometry_from_parts(
            &self.label,
            self.hint.as_ref(),
            self.hint_fill,
            self.icon,
            self.image.as_ref(),
            self.danger,
            self.disabled,
            self.size,
            style,
            palette,
            theme,
            parts,
        )
    }
}

impl crate::WidgetVisual for ActionMenuItemVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_MENU)
    }

    fn measures_text(&self) -> bool {
        true
    }

    /// The icon, the hint and the check column beside the label, so that a
    /// menu sized to its content has room for the whole row.
    fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> crate::WidgetVisualContent {
        let theme = world.node_theme(id);
        let gap = theme.spacing().md;
        let leading = if self.image.is_some() {
            row_image_size(self.size, theme.typography()) + gap
        } else if self.icon.is_some() {
            self.size.text_size_in(theme.typography()) + gap
        } else {
            0.0
        };
        let hint = self.hint.as_ref().map_or(0.0, |hint| {
            let text = world
                .chrome_text_measure(id)
                .width(hint, theme.typography().hint, None);
            gap + text + 2.0 * self.hint_fill.map_or(0.0, |_| theme.spacing().sm)
        });
        crate::WidgetVisualContent {
            width: leading
                + hint
                + self.check_column_reserve(id, world)
                + self.trailing_mark_reserve(id, world),
            ..crate::WidgetVisualContent::default()
        }
    }

    fn offsets_overflowing_inline_text(&self) -> bool {
        true
    }

    fn tracks_text_content_part_budget(&self) -> bool {
        true
    }

    fn caps_control_text(&self) -> bool {
        true
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn content_layout_changed(&self, prev: Option<&dyn std::any::Any>) -> bool {
        let Some(old) = prev.and_then(|any| any.downcast_ref::<Self>()) else {
            return true;
        };
        (
            self.hint.as_deref(),
            self.hint_fill.is_some(),
            self.icon.is_some(),
            self.image.is_some(),
            self.mark.reserves_lane(),
            self.size,
        ) != (
            old.hint.as_deref(),
            old.hint_fill.is_some(),
            old.icon.is_some(),
            old.image.is_some(),
            old.mark.reserves_lane(),
            old.size,
        )
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        _content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(self.content_parts_for(id, world, bounds))
    }

    fn node_text_max_width(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _layout: LayoutBox,
        available_width: f32,
        _available_height: f32,
    ) -> Option<f32> {
        Some(
            world
                .content_part_box(id, crate::LayoutPartKind::TextContent)
                .map_or(available_width, |part| part.width.max(0.0)),
        )
    }

    fn paint(&self, ctx: &crate::WidgetPaintCtx<'_>) -> crate::WidgetPaintOutput {
        let parts = ctx.content_parts();
        let geometry =
            self.geometry_from_parts(ctx.style, &ctx.style_model.palette, ctx.theme, &parts);
        let mut out = crate::WidgetPaintOutput {
            ..crate::WidgetPaintOutput::new()
        };
        if let Some(image) = geometry.image.as_ref() {
            // Slots 2..=4 are the label, the icon and the hint.
            crate::widget_visual::push_component_image(&mut out, 5, 6, image, |op| op);
        }
        if let Some((icon, bounds, color)) = geometry.icon {
            out.push(
                3,
                crate::WidgetPaintOp::Icon(crate::WidgetIcon {
                    bounds,
                    glyph: crate::WidgetGlyph::Icon(icon),
                    color: Some(color.into()),
                    align_to_adjacent_text: false,
                }),
            );
        }
        out.push_tagged(
            crate::WidgetNodeText {
                bounds: crate::NodeTextBounds::At(geometry.label.bounds),
                clip: crate::NodeTextClip::None,
                adopt: crate::NodeTextAdopt::WhenRich,
                style: Some(Box::new(crate::WidgetTextStyleOverride {
                    color: geometry.label.color,
                    font_size: geometry.label.font_size,
                    font_weight: geometry.label.font_weight,
                    horizontal_alignment: crate::TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    ..Default::default()
                })),
            }
            .or_own(2, geometry.label.content, ctx.node_text()),
        );
        // Slots paint in order: a tag's text sits above its pill.
        let mut hint_slot = 4;
        if let Some((pill, color)) = geometry.hint_fill {
            out.push(8, crate::WidgetPaintOp::Quad(hint_tag_quad(pill, color)));
            hint_slot = 9;
        }
        if let Some(hint) = geometry.hint {
            out.push(
                hint_slot,
                crate::WidgetPaintOp::Text(crate::WidgetText {
                    bounds: hint.bounds,
                    content: hint.content,
                    color: hint.color,
                    font_size: hint.font_size,
                    font_weight: hint.font_weight,
                    horizontal_alignment: crate::TextHorizontalAlignment::End,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    ..Default::default()
                }),
            );
        }
        if let Some(mark) = self.mark_region(
            ctx.id,
            ctx.world,
            ctx.bounds,
            &ctx.style_model.palette,
            ctx.theme,
        ) {
            out.push(
                7,
                crate::WidgetPaintOp::Text(crate::WidgetText {
                    bounds: mark.bounds,
                    content: mark.content,
                    color: mark.color,
                    font_size: mark.font_size,
                    font_weight: mark.font_weight,
                    horizontal_alignment: crate::TextHorizontalAlignment::Center,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ..Default::default()
                }),
            );
        }
        out
    }
}

/// The pill of a hint drawn as a tag and the box its text takes inside it:
/// `part` is the hint's lane, already `pad` wider on each side than the text,
/// and the pill is one `height` tall in the middle of it.
pub(crate) fn hint_tag_boxes(part: LayoutBox, pad: f32, height: f32) -> (LayoutBox, LayoutBox) {
    let height = height.min(part.height);
    let pill = LayoutBox {
        x: part.x,
        y: part.y + (part.height - height) / 2.0,
        width: part.width,
        height,
    };
    let text = LayoutBox {
        x: part.x + pad,
        y: part.y,
        width: (part.width - 2.0 * pad).max(0.0),
        height: part.height,
    };
    (pill, text)
}

pub(crate) fn hint_tag_quad(pill: LayoutBox, color: [f32; 4]) -> crate::WidgetQuad {
    crate::WidgetQuad {
        rect: pill,
        fill: Some(color.into()),
        corner_radius: [pill.height / 2.0; 4],
        ..Default::default()
    }
}

pub(crate) fn menu_content_parts(
    bounds: LayoutBox,
    padding: f32,
    gap: f32,
    icon_size: Option<f32>,
    hint_width: Option<f32>,
) -> crate::layout_engine::parts::ContentParts {
    use crate::LayoutPartKind;
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::{FlexPart, content_parts, flex_parts};
    use nana_ui_core::{AlignSpec, FlexDirection, JustifySpec};
    let bounds = crate::layout_result::inset(bounds, 0.0, padding, 0.0, padding);
    let mut label = FlexPart::new(LayoutPartKind::TextContent, Size::default());
    label.grow = 1.0;
    label.align = AlignSpec::Stretch;
    label.gap_after = if hint_width.is_some() { gap } else { 0.0 };
    content_parts(flex_parts(
        bounds,
        FlexDirection::Row,
        JustifySpec::Start,
        false,
        [
            icon_size.map(|size| {
                let mut part = FlexPart::new(LayoutPartKind::LeadingContent, Size::new(size, size));
                part.gap_after = gap;
                part
            }),
            Some(label),
            hint_width.map(|width| {
                let mut part = FlexPart::new(LayoutPartKind::Hint, Size::new(width, bounds.height));
                part.align = AlignSpec::Stretch;
                part
            }),
        ],
    ))
}

/// Splits an option row's already-reserved text lane into label and hint
/// boxes. The caller owns colors and text payloads; this helper owns fit and
/// end-edge arithmetic for every menu surface.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_option_text_boxes(
    mut label: LayoutBox,
    label_text: &str,
    hint: Option<&str>,
    label_size: f32,
    hint_size: f32,
    hint_pad: f32,
    gap: f32,
    minimum: f32,
    measure: impl Fn(&str, f32) -> f32,
) -> (LayoutBox, Option<LayoutBox>) {
    let Some(hint) = hint.filter(|hint| !hint.is_empty()) else {
        return (label, None);
    };
    let label_natural = measure(label_text, label_size);
    let hint_natural = measure(hint, hint_size) + 2.0 * hint_pad;
    let room = label.width - label_natural.min(label.width) - gap;
    if room < hint_natural.min(minimum) {
        return (label, None);
    }
    let width = hint_natural.min(room);
    let right = label.x + label.width;
    label.width = (label.width - width - gap).max(0.0);
    (
        label,
        Some(LayoutBox {
            x: right - width,
            y: label.y,
            width,
            height: label.height,
        }),
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn action_menu_item_geometry_in(
    bounds: LayoutBox,
    label: &Arc<str>,
    hint: Option<&Arc<str>>,
    icon: Option<Icon>,
    danger: bool,
    disabled: bool,
    size: ControlSize,
    style: &ComputedStyle,
    palette: &SemanticPalette,
    metrics: ThemeMetrics,
    measure: crate::text_width::ChromeTextMeasure<'_>,
    theme: &nana_ui_core::CompiledTheme,
) -> ActionMenuItemGeometry {
    let parts = menu_content_parts(
        bounds,
        size.padding_x_in(metrics),
        theme.spacing().md,
        icon.map(|_| size.text_size_in(theme.typography())),
        hint.map(|hint| measure.width(hint, theme.typography().hint, None)),
    );
    action_menu_item_geometry_from_parts(
        label, hint, None, icon, None, danger, disabled, size, style, palette, theme, &parts,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn action_menu_item_geometry_from_parts(
    label: &Arc<str>,
    hint: Option<&Arc<str>>,
    hint_fill: Option<SemanticColorRole>,
    icon: Option<Icon>,
    image: Option<&TextureSlotName>,
    danger: bool,
    disabled: bool,
    size: ControlSize,
    style: &ComputedStyle,
    palette: &SemanticPalette,
    theme: &nana_ui_core::CompiledTheme,
    parts: &crate::layout_engine::parts::ContentParts,
) -> ActionMenuItemGeometry {
    use crate::LayoutPartKind;
    use crate::layout_engine::parts::part_bounds;
    let menu = theme.recipes().menu();
    let opacity = theme.style_model().opacity;
    let color = |role| palette.get_in(role, opacity).as_rgba_array();
    let icon_color = color(if disabled {
        menu.item_disabled_foreground
    } else if danger {
        menu.item_danger_foreground
    } else {
        menu.item_icon
    });
    let leading = part_bounds(parts, LayoutPartKind::LeadingContent);
    // The picture takes the icon's lane; the parts sized it for whichever
    // the row shows.
    let image = image
        .zip(leading)
        .map(|(slot, bounds)| row_image(slot, bounds, palette));
    let icon = icon
        .filter(|_| image.is_none())
        .zip(leading)
        .map(|(icon, bounds)| (icon, bounds, icon_color));
    let foreground: nana_ui_core::PaintColor = if disabled {
        color(menu.item_disabled_foreground).into()
    } else if danger {
        color(menu.item_danger_foreground).into()
    } else {
        style
            .color_in_authored_space()
            .unwrap_or_else(|| color(menu.item_foreground).into())
    };
    let hint_part = hint.map(|_| part_bounds(parts, LayoutPartKind::Hint).unwrap_or_default());
    let tag = hint_fill.zip(hint_part).map(|(role, part)| {
        let (pill, text) = hint_tag_boxes(part, theme.spacing().sm, theme.typography().line);
        (pill, text, color(role))
    });
    ActionMenuItemGeometry {
        icon,
        image,
        hint_fill: tag.map(|(pill, _, color)| (pill, color)),
        label: ComponentTextRegion {
            bounds: part_bounds(parts, LayoutPartKind::TextContent).unwrap_or_default(),
            content: Arc::clone(label).into(),
            color: Some(foreground),
            font_size: size.text_size_in(theme.typography()),
            font_weight: Some(theme.typography().weight(menu.item_label_weight)),
        },
        hint: hint.zip(hint_part).map(|(hint, part)| ComponentTextRegion {
            bounds: tag.map_or(part, |(_, text, _)| text),
            content: Arc::clone(hint).into(),
            color: Some(color(menu.item_hint).into()),
            font_size: theme.typography().hint,
            font_weight: None,
        }),
        background: style.background,
    }
}

/// Where a `width` × `height` surface hung from the point `(x, y)` with
/// `placement` lands in `viewport`: [`crate::resolve_anchored_surface`] for a
/// point, the placement layout gives an [`nana_ui_core::AnchorSpec`]. It
/// flips above (or before) the point where only that side fits.
pub fn resolve_anchored_origin(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    viewport: LayoutBox,
    placement: AnchoredMenuPlacement,
) -> (f32, f32) {
    let (side, alignment) = placement.popover();
    let surface = crate::popover::resolve_anchored_surface(
        LayoutBox {
            x,
            y,
            width: 0.0,
            height: 0.0,
        },
        width,
        height,
        viewport,
        side,
        alignment,
        0.0,
        crate::popover::AnchorOverflow::Shift,
    );
    (surface.x, surface.y)
}

fn layout_box_array(bounds: LayoutBox) -> [f32; 4] {
    [bounds.x, bounds.y, bounds.width, bounds.height]
}

fn search_field_height(metrics: nana_ui_core::ThemeMetrics) -> f32 {
    ControlSize::Small.height_in(metrics)
}

pub(crate) fn context_menu_height_in(
    item_count: usize,
    searchable: bool,
    metrics: nana_ui_core::ThemeMetrics,
    theme: &nana_ui_core::CompiledTheme,
) -> f32 {
    let menu = theme.recipes().menu();
    let pad = theme.spacing().resolve(menu.surface_padding);
    let gap = theme.spacing().resolve(menu.item_gap);
    let count = item_count.max(1) as f32;
    let item = ControlSize::Small.height_in(metrics);
    let list = pad * 2.0 + count * item + (count - 1.0).max(0.0) * gap;
    if searchable {
        list + search_field_height(metrics) + pad
    } else {
        list
    }
}

fn menu_spoken_name(label: &Arc<str>, accessible_name: Option<&Arc<str>>) -> Arc<str> {
    accessible_name
        .filter(|name| !name.is_empty())
        .cloned()
        .unwrap_or_else(|| Arc::clone(label))
}

/// `search_placeholder`: what an empty search field shows.
#[allow(clippy::too_many_arguments)]
pub(crate) fn context_menu_geometry_in(
    bounds: LayoutBox,
    query: Option<&Arc<str>>,
    rows: &[SelectOptionData],
    highlighted: Option<usize>,
    menu_scroll: SelectMenuScroll,
    style_model: nana_ui_core::StyleModelRef,
    search_placeholder: &Arc<str>,
    measure: crate::text_width::ChromeTextMeasure<'_>,
    theme: &nana_ui_core::CompiledTheme,
) -> MenuSurfaceGeometry {
    let palette = &style_model.palette;
    let metrics = style_model.metrics;
    let menu = theme.recipes().menu();
    let opacity = style_model.opacity;
    let color = |role| palette.get_in(role, opacity).as_rgba_array();
    let pad = theme.spacing().resolve(menu.surface_padding);
    let gap = theme.spacing().resolve(menu.item_gap);
    let searchable = query.is_some();
    let search_height = search_field_height(metrics);
    let search_field = searchable.then(|| LayoutBox {
        x: bounds.x + pad,
        y: bounds.y + pad,
        width: (bounds.width - pad * 2.0).max(0.0),
        height: search_height,
    });
    let search = search_field.map(|field| {
        let empty = query.is_none_or(|query| query.trim().is_empty());
        ComponentTextRegion {
            bounds: field,
            content: if empty {
                Arc::clone(search_placeholder).into()
            } else {
                Arc::clone(query.expect("searchable query")).into()
            },
            color: Some(if empty {
                palette.faint.as_rgba_array().into()
            } else {
                color(menu.item_foreground).into()
            }),
            font_size: ControlSize::Small.text_size_in(theme.typography()),
            font_weight: None,
        }
    });
    let list_top = if searchable {
        bounds.y + pad + search_height + pad
    } else {
        bounds.y + pad
    };
    let list_bottom = (bounds.y + bounds.height - pad).max(list_top);
    let viewport_height = (list_bottom - list_top).max(0.0);
    let rows_viewport = LayoutBox {
        x: bounds.x + pad,
        y: list_top,
        width: (bounds.width - pad * 2.0).max(0.0),
        height: viewport_height,
    };
    let item_height = ControlSize::Small.height_in(metrics);
    let natural_list_height = if rows.is_empty() {
        0.0
    } else {
        rows.len() as f32 * item_height + (rows.len() - 1) as f32 * gap
    };
    let overflow = natural_list_height - viewport_height;
    let max_scroll = if overflow <= 0.01 { 0.0 } else { overflow };
    let scroll = crate::select::menu_scroll_offset(
        menu_scroll.offset,
        None,
        item_height,
        viewport_height,
        max_scroll,
        0.0,
        gap,
    );
    let scrollbar_bounds = LayoutBox {
        x: bounds.x + 1.0,
        y: list_top,
        width: (bounds.width - 2.0).max(0.0),
        height: viewport_height,
    };
    let scrollbar = (max_scroll > 0.0)
        .then(|| {
            crate::select::menu_scrollbar(
                scrollbar_bounds,
                natural_list_height,
                viewport_height,
                scroll,
                menu_scroll,
                style_model,
                theme.recipes().scrollbar(),
            )
        })
        .flatten();
    let rows_right = scrollbar.map_or(bounds.x + bounds.width - pad, |bar| {
        (bar.lane.x - pad).max(bounds.x + pad)
    });
    let size = ControlSize::Small;
    let check_reserve = if rows.iter().any(|row| row.mark.reserves_lane()) {
        theme.typography().line
    } else {
        0.0
    };
    let options = rows
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let y = list_top + index as f32 * (item_height + gap) - scroll;
            let selected = highlighted == Some(index);
            let row = LayoutBox {
                x: bounds.x + pad,
                y,
                width: (rows_right - (bounds.x + pad)).max(0.0),
                height: item_height,
            };
            let content = LayoutBox {
                x: row.x + check_reserve,
                width: (row.width - check_reserve).max(0.0),
                ..row
            };
            let icon_color = color(if option.disabled {
                menu.item_disabled_foreground
            } else {
                menu.item_icon
            });
            let (label_x, icon, image) = menu_option_icon(
                content,
                option.icon,
                option.image.as_ref(),
                size,
                icon_color,
                palette,
                metrics,
                theme,
            );
            let label_right = row.x + row.width - size.padding_x_in(metrics);
            let label_box = LayoutBox {
                x: label_x,
                y: row.y,
                width: (label_right - label_x).max(0.0),
                height: row.height,
            };
            let (label_box, hint_box) = menu_option_text_boxes(
                label_box,
                &option.label,
                option.hint.as_deref(),
                size.text_size_in(theme.typography()),
                size.caption_size(),
                0.0,
                crate::select::HINT_GAP,
                theme.spacing().xxxl,
                |text, size| measure.width(text, size, None),
            );
            crate::SelectOptionGeometry {
                bounds: row,
                hint_fill: None,
                label: ComponentTextRegion {
                    bounds: label_box,
                    content: Arc::clone(&option.label).into(),
                    color: Some(
                        color(if option.disabled {
                            menu.item_disabled_foreground
                        } else {
                            menu.item_foreground
                        })
                        .into(),
                    ),
                    font_size: size.text_size_in(theme.typography()),
                    font_weight: Some(theme.typography().weight(menu.item_label_weight)),
                },
                rich_content: option.content.clone(),
                hint: hint_box.map(|bounds| ComponentTextRegion {
                    bounds,
                    content: option.hint.clone().unwrap_or_default().into(),
                    color: Some(
                        color(if option.disabled {
                            menu.item_disabled_foreground
                        } else {
                            menu.item_hint
                        })
                        .into(),
                    ),
                    font_size: size.caption_size(),
                    font_weight: None,
                }),
                selected,
                checked: option.checked,
                disabled: option.disabled,
                background: selected.then(|| color(menu.item_hover_background)),
                icon,
                image,
            }
        })
        .collect();
    MenuSurfaceGeometry {
        trigger_surface: None,
        trigger: None,
        trigger_icon: None,
        trigger_trailing_icon: None,
        trigger_image: None,
        surface: bounds,
        viewport: rows_viewport,
        search,
        search_field,
        options,
        scroll,
        max_scroll,
        scrollbar,
        elevation: ComponentElevation::from_shadow(theme.effects().shadow(menu.surface_elevation)),
        background: color(menu.surface_background),
        border: color(menu.surface_border),
    }
}

pub(crate) fn context_menu_option_at(
    geometry: &MenuSurfaceGeometry,
    x: f32,
    y: f32,
) -> Option<usize> {
    let in_viewport = geometry.viewport.width <= 0.0 || geometry.viewport.contains(x, y);
    if !in_viewport || geometry.scrollbar.is_some_and(|bar| bar.contains(x, y)) {
        return None;
    }
    geometry
        .options
        .iter()
        .position(|option| !option.disabled && option.bounds.contains(x, y))
}

/// A context menu row's leading lane: the picture when it has one (centred
/// on the row, [`row_image_size`] across), else its icon on the text's glyph
/// centre. Returns where the label starts.
#[allow(clippy::too_many_arguments)]
fn menu_option_icon(
    row: LayoutBox,
    icon: Option<Icon>,
    image: Option<&TextureSlotName>,
    size: ControlSize,
    color: [f32; 4],
    palette: &SemanticPalette,
    metrics: ThemeMetrics,
    theme: &nana_ui_core::CompiledTheme,
) -> (
    f32,
    Option<(Icon, LayoutBox, [f32; 4])>,
    Option<ComponentImage>,
) {
    let mut cursor = row.x + size.padding_x_in(metrics);
    if let Some(slot) = image {
        let extent = row_image_size(size, theme.typography()).min(row.height);
        let bounds = LayoutBox {
            x: cursor,
            y: row.y + (row.height - extent) / 2.0,
            width: extent,
            height: extent,
        };
        cursor += extent + theme.spacing().md;
        return (cursor, None, Some(row_image(slot, bounds, palette)));
    }
    let icon_size = size.text_size_in(theme.typography());
    let icon = icon.map(|icon| {
        let bounds = LayoutBox {
            x: cursor,
            y: icon_y_on_text_glyph_center(
                row.y,
                row.height,
                size.text_size_in(theme.typography()),
                Some(LineHeightSpec::Absolute(if size == ControlSize::Large {
                    theme.typography().line_tall
                } else {
                    theme.typography().line
                })),
                true,
                icon_size,
            ),
            width: icon_size,
            height: icon_size,
        };
        cursor += icon_size + theme.spacing().md;
        (icon, bounds, color)
    });
    (cursor, icon, None)
}

/// Edge of a menu row's round picture ([`ActionMenuItem::leading_image`]):
/// the row's text line box. One step past the text size an icon takes, so a
/// face reads, and no taller than the line the row's label already holds, so
/// a row with a picture is as tall as one without.
pub(crate) const fn row_image_size(
    size: ControlSize,
    typography: nana_ui_core::TypographyTokens,
) -> f32 {
    match size {
        ControlSize::Large => typography.line_tall,
        ControlSize::Small | ControlSize::Medium => typography.line,
    }
}

/// A row's picture in `bounds`, over the placeholder circle an empty
/// [`crate::Avatar`] shows (`Subtle`).
pub(crate) fn row_image(
    slot: &TextureSlotName,
    bounds: LayoutBox,
    palette: &SemanticPalette,
) -> ComponentImage {
    ComponentImage {
        bounds,
        resource: slot.clone(),
        placeholder: palette.subtle.as_rgba_array(),
    }
}

fn value_segments(value: &str) -> Vec<&str> {
    value
        .split('/')
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn item_matches_query(item: &ContextMenuItem, query: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    let query = query.to_lowercase();
    item.label.to_lowercase().contains(&query)
        || item.value.to_lowercase().contains(&query)
        || item
            .hint
            .as_ref()
            .is_some_and(|hint| hint.to_lowercase().contains(&query))
}

/// The row a submenu hangs from, drawn like an [`ActionMenuItem`] at the
/// small step; while its surface is open it keeps the hover wash.
pub(crate) fn submenu_row_style(
    menu: &nana_ui_core::MenuRecipe,
    open: bool,
    disabled: bool,
) -> NodeStyle {
    ActionMenuItem::new("")
        .active(open)
        .disabled(disabled)
        .effective_style(menu)
}

/// The check column the items beside `id` leave, when one of them is a
/// check or a radio.
pub(crate) fn menu_row_check_column(id: StableNodeId, world: &UiWorld) -> f32 {
    if sibling_reserves_check_column(id, world, crate::MenuItemMark::Command, false) {
        world.node_theme(id).typography().line
    } else {
        0.0
    }
}

fn item_style(size: ControlSize) -> NodeStyle {
    let mut theme = nana_ui_core::ThemeLayout::default();
    theme.control_typography(size);
    theme.font_weight =
        Some(nana_ui_core::ThemeToken::Weight(nana_ui_core::TextWeight::Medium).into());
    NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            theme: theme.into(),
            width: Some(LengthSpec::Fill),
            font_size: Some(size.text_size()),
            line_height: Some(LineHeightSpec::Absolute(size.line_height())),
            ..nana_ui_core::LayoutStyle::default()
        }),
        interaction: InteractionStyle {
            hovered: SemanticPaint {
                background: Some(SemanticColorRole::Hover),
                ..SemanticPaint::default()
            },
            pressed: SemanticPaint {
                background: Some(SemanticColorRole::Active),
                ..SemanticPaint::default()
            },
            selected: SemanticPaint {
                background: Some(SemanticColorRole::Hover),
                ..SemanticPaint::default()
            },
            disabled: SemanticPaint {
                foreground: Some(SemanticColorRole::Faint),
                ..SemanticPaint::default()
            },
            ..InteractionStyle::default()
        }
        .into(),
        text_vertical_alignment: TextVerticalAlignment::Center,
        ..NodeStyle::default()
    }
    .with_shape(Some(nana_ui_core::ShapeRole::MenuRow))
    .with_control_height(Some(nana_ui_core::ControlHeight::Exact(size)))
    .with_control_padding_x(Some(size.into()))
    .with_foreground(Some(SemanticColorRole::Text))
}

impl UiWorld {
    /// Page-space geometry of a [`ActionMenuItemVisual`] node, matching extraction.
    pub fn action_menu_item_geometry(&self, id: StableNodeId) -> Option<ActionMenuItemGeometry> {
        self.query_visual_geometry::<ActionMenuItemVisual, _>(
            id,
            true,
            None,
            false,
            |visual, style| {
                let style = style?;
                let style_model = self.node_style_model(id);
                let parts = self.component_content_parts(id);
                Some(visual.geometry_from_parts(
                    style,
                    &style_model.palette,
                    self.node_theme(id),
                    &parts,
                ))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framework::AppContext;
    use crate::{Activate, DocumentId};

    const HINT_TEXT_SIZE: f32 = nana_ui_core::TypographyTokens::DEFAULT.hint;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    #[test]
    fn action_menu_item_projects_label_hint_and_danger() {
        let mut context = AppContext::new();
        let item = context
            .create_component(
                document(),
                ActionMenuItem::new("Delete")
                    .hint("⌫")
                    .danger(true)
                    .leading(Icons::Close),
            )
            .unwrap();
        let id = item.stable_id();
        assert!(matches!(
            context.world().widget_visual_as::<ActionMenuItemVisual>(id),
            Some(ActionMenuItemVisual { danger: true, .. })
        ));
        assert_eq!(context.world().text(id), Some("Delete"));
        assert_eq!(
            context.world().node_style(id).unwrap().foreground_role(),
            Some(SemanticColorRole::Danger)
        );
        let a11y = context.world().accessibility(id).unwrap();
        assert_eq!(a11y.role, AccessibilityRole::MenuItem);
        assert_eq!(a11y.description.as_deref(), Some("⌫"));
    }

    #[test]
    fn disabled_action_menu_item_does_not_activate() {
        let mut context = AppContext::new();
        let item = context
            .create_component(document(), ActionMenuItem::new("Rename").disabled(true))
            .unwrap();
        let fired = Arc::new(std::sync::Mutex::new(false));
        let flag = Arc::clone(&fired);
        context
            .on(item, move |_item, _event: &Activate, _| {
                *flag.lock().unwrap() = true;
            })
            .unwrap();
        assert!(!context.activate_action_menu_item(item).unwrap());
        assert!(!*fired.lock().unwrap());
    }

    /// A long menu keeps every option's label: options take their slots
    /// from namespaces of their own, so the 31st option's background no
    /// longer lands on the first option's label.
    #[test]
    fn a_long_context_menu_paints_every_option_in_a_slot_of_its_own() {
        const OPTIONS: usize = 45;
        let mut menu = ContextMenu::new(24.0, 36.0).items((0..OPTIONS).map(|index| {
            ContextMenuItem::new(format!("item-{index}"), format!("Item {index}"))
                .icon(crate::Icons::Eye)
        }));
        // the highlighted option paints a background
        menu.highlighted = Some(40);
        let mut context = AppContext::new();
        let menu = context.create_component(document(), menu).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(800.0, 4000.0))
            .unwrap();
        // through the handle, so the duplicate-slot check runs too
        let out = context
            .world()
            .widget_paint(menu.stable_id())
            .expect("menu paint");
        assert_eq!(out.first_duplicate_slot(), None);
        let in_namespace = |namespace: u32| {
            out.ops
                .iter()
                .filter(|op| op.slot >> 32 == u64::from(namespace))
                .count()
        };
        assert_eq!(in_namespace(crate::CONTEXT_MENU_LABELS), OPTIONS);
        assert_eq!(in_namespace(crate::CONTEXT_MENU_ICONS), OPTIONS);
        assert_eq!(in_namespace(crate::CONTEXT_MENU_BACKGROUNDS), 1);
    }

    #[test]
    fn context_menu_selects_and_dismisses() {
        let mut menu = ContextMenu::new(24.0, 36.0).items([
            ContextMenuItem::new("rename", "Rename"),
            ContextMenuItem::new("delete", "Delete").danger(true),
        ]);
        assert!(menu.open);
        assert_eq!(
            menu.select_index(1),
            Some(ContextMenuEvent::Select(Arc::from("delete")))
        );
        assert!(!menu.open);
        menu.open = true;
        menu.dismiss();
        assert!(!menu.open);
        assert!(menu.active_path.is_empty());
    }

    #[test]
    fn context_menu_opens_nested_child_and_selects_leaf() {
        let mut menu = ContextMenu::new(24.0, 36.0).items([
            ContextMenuItem::new("file", "File"),
            ContextMenuItem::new("file/rename", "Rename"),
            ContextMenuItem::new("file/delete", "Delete"),
            ContextMenuItem::new("edit", "Edit"),
        ]);
        let visible: Vec<_> = menu
            .visible_items()
            .into_iter()
            .map(|item| item.value)
            .collect();
        assert_eq!(
            visible,
            [Arc::<str>::from("file"), Arc::<str>::from("edit")]
        );
        assert_eq!(menu.select_index(0), None);
        assert!(menu.open);
        assert_eq!(menu.active_path.as_slice(), &[Arc::<str>::from("file")]);
        let visible: Vec<_> = menu
            .visible_items()
            .into_iter()
            .map(|item| item.value)
            .collect();
        assert_eq!(
            visible,
            [
                Arc::<str>::from("file/rename"),
                Arc::<str>::from("file/delete")
            ]
        );
        assert_eq!(
            menu.select_index(0),
            Some(ContextMenuEvent::Select(Arc::from("file/rename")))
        );
        assert!(!menu.open);
        assert!(menu.active_path.is_empty());

        menu.open = true;
        assert_eq!(menu.select_index(0), None);
        assert!(menu.back());
        assert!(menu.active_path.is_empty());
        assert!(!menu.back());
        assert_eq!(
            menu.select_index(1),
            Some(ContextMenuEvent::Select(Arc::from("edit")))
        );
    }

    #[test]
    fn context_menu_query_hides_non_matching_items() {
        let menu = ContextMenu::new(24.0, 36.0)
            .items([
                ContextMenuItem::new("file/rename", "Rename").hint("Ctrl+R"),
                ContextMenuItem::new("file/delete", "Delete"),
                ContextMenuItem::new("edit", "Edit"),
            ])
            .searchable(true)
            .query("REN");
        let visible: Vec<_> = menu
            .visible_items()
            .into_iter()
            .map(|item| item.value)
            .collect();
        assert_eq!(visible, [Arc::<str>::from("file/rename")]);

        let by_hint = menu.clone().query("ctrl");
        assert_eq!(
            by_hint
                .visible_items()
                .into_iter()
                .map(|item| item.value)
                .collect::<Vec<_>>(),
            [Arc::<str>::from("file/rename")]
        );

        let empty = menu.clone().query("");
        let root: Vec<_> = empty
            .visible_items()
            .into_iter()
            .map(|item| item.value)
            .collect();
        assert_eq!(root, [Arc::<str>::from("file"), Arc::<str>::from("edit")]);
        // The projection sizes the menu from the rows it shows; the
        // component's own style holds no height of its own.
        assert_eq!(empty.style.layout.height, None);
        assert_eq!(menu.style.layout.height, None);
        let theme = nana_ui_core::CompiledTheme::default();
        let height = |items: usize, searchable: bool| {
            context_menu_height_in(items, searchable, nana_ui_core::UI_METRICS, &theme)
        };
        assert!(height(1, true) < height(2, true));
        assert!(height(1, true) > height(1, false));
    }

    #[test]
    fn text_input_state_is_the_query_authority() {
        let mut menu = ContextMenu::new(24.0, 36.0)
            .items([
                ContextMenuItem::new("rename", "Rename"),
                ContextMenuItem::new("delete", "Delete"),
            ])
            .searchable(true)
            .query("rename");
        menu.state.replace_value("delete");

        assert_eq!(menu.query_text(), "delete");
        assert_eq!(menu.visible_items()[0].value.as_ref(), "delete");
    }

    #[test]
    fn context_menu_projects_item_icons_into_menu_surface_rows() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0).items([
                    ContextMenuItem::new("add", "Add").icon(Icons::Add),
                    ContextMenuItem::new("rename", "Rename"),
                ]),
            )
            .unwrap();
        match context
            .world()
            .widget_visual_as::<MenuSurfaceVisual>(menu.stable_id())
        {
            Some(visual) => {
                assert_eq!(visual.rows.len(), 2);
                assert_eq!(visual.rows[0].icon, Some(Icons::Add));
                assert_eq!(visual.rows[1].icon, None);
            }
            other => panic!("context menu visual: {other:?}"),
        }
    }

    #[test]
    fn context_menu_projects_virtual_menu_item_semantics() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("open", "打开"),
                        ContextMenuItem::new("delete", "删除")
                            .hint("⌫")
                            .disabled(true),
                    ])
                    .open(true),
            )
            .unwrap();
        let nodes = context.world().project_accessibility(document());
        let root = nodes
            .iter()
            .find(|node| node.id == menu.stable_id())
            .expect("context menu semantics");
        assert_eq!(root.role, AccessibilityRole::Menu);
        assert_eq!(root.children.len(), 2);
        let first = nodes
            .iter()
            .find(|node| node.id == root.children[0])
            .expect("first virtual menu item");
        assert_eq!(first.role, AccessibilityRole::MenuItem);
        assert_eq!(first.label.as_deref(), Some("打开"));
        assert!(!first.disabled);
        let second = nodes
            .iter()
            .find(|node| node.id == root.children[1])
            .expect("second virtual menu item");
        assert_eq!(second.description.as_deref(), Some("⌫"));
        assert!(second.disabled);
        let (owner, slot) = crate::decode_virtual_menu_item(second.id).unwrap();
        assert_eq!(owner, menu.stable_id());
        assert_eq!(
            context
                .world()
                .virtual_menu_row_index(menu.stable_id(), slot),
            Some(1)
        );
    }

    #[test]
    fn marked_menu_rows_project_name_role_checked_and_selected() {
        let mut context = AppContext::new();
        let mut menu = ContextMenu::new(8.0, 12.0)
            .items([
                ContextMenuItem::new("pin", "取消窗口置顶").check(true),
                ContextMenuItem::new("stage-a", "场景 1").radio(true),
                ContextMenuItem::new("stage-b", "场景 2").radio(false),
                ContextMenuItem::new("spout", "Spout").named("输出 Spout"),
            ])
            .open(true);
        menu.highlighted = Some(3);
        let menu = context.create_component(document(), menu).unwrap();
        let nodes = context.world().project_accessibility(document());
        let root = nodes
            .iter()
            .find(|node| node.id == menu.stable_id())
            .expect("context menu");
        let row = |index: usize| {
            nodes
                .iter()
                .find(|node| node.id == root.children[index])
                .expect("menu row")
        };
        let pin = row(0);
        assert_eq!(pin.role, AccessibilityRole::Checkbox);
        assert_eq!(pin.label.as_deref(), Some("取消窗口置顶"));
        assert_eq!(pin.checked, Some(true));
        assert_eq!(pin.selected, None);
        let current = row(1);
        assert_eq!(current.role, AccessibilityRole::Radio);
        assert_eq!(current.label.as_deref(), Some("场景 1"));
        assert_eq!(current.checked, Some(true));
        assert_eq!(current.selected, Some(true));
        let other = row(2);
        assert_eq!(other.role, AccessibilityRole::Radio);
        assert_eq!(other.checked, Some(false));
        assert_eq!(other.selected, None);
        let command = row(3);
        assert_eq!(command.role, AccessibilityRole::MenuItem);
        assert_eq!(command.label.as_deref(), Some("输出 Spout"));
        assert_eq!(command.checked, None);
        assert_eq!(command.selected, None);
        assert!(command.focused);
        assert!(!pin.focused);
    }

    #[test]
    fn accessibility_click_activates_context_menu_virtual_item() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([ContextMenuItem::new("open", "打开")])
                    .open(true),
            )
            .unwrap();
        let selected = Arc::new(std::sync::Mutex::new(None::<Arc<str>>));
        let observed = Arc::clone(&selected);
        context
            .on(menu, move |_menu, event: &ContextMenuEvent, _cx| {
                if let ContextMenuEvent::Select(value) = event {
                    *observed.lock().unwrap() = Some(Arc::clone(value));
                }
            })
            .unwrap();
        let nodes = context.world().project_accessibility(document());
        let row = nodes
            .iter()
            .find(|node| node.role == AccessibilityRole::MenuItem)
            .expect("virtual menu item");
        assert!(
            context
                .apply_accessibility_action(
                    document(),
                    crate::AccessibilityActionRequest {
                        target: row.id,
                        // Offscreen/agent clients send the generic Click
                        // action. The framework resolves this virtual target
                        // back to the retained ContextMenu row.
                        action: crate::AccessibilityAction::Click,
                    },
                )
                .unwrap()
        );
        assert_eq!(selected.lock().unwrap().as_deref(), Some("open"));
        assert!(!context.read(menu, |menu| menu.open).unwrap());
    }

    #[test]
    fn accessibility_click_rejects_wrong_virtual_menu_target() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([ContextMenuItem::new("open", "打开")])
                    .open(true),
            )
            .unwrap();
        let row = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| node.role == AccessibilityRole::MenuItem)
            .expect("virtual menu item");
        let wrong_menu = StableNodeId::new(menu.stable_id().get() + 1).unwrap();
        assert!(
            !context
                .apply_accessibility_action(
                    document(),
                    crate::AccessibilityActionRequest {
                        target: row.id,
                        action: crate::AccessibilityAction::ActivateMenuItem {
                            menu: wrong_menu,
                            slot: crate::decode_virtual_menu_item(row.id).unwrap().1,
                        },
                    },
                )
                .unwrap()
        );
        assert!(context.read(menu, |menu| menu.open).unwrap());
    }

    #[test]
    fn accessibility_click_reports_nested_context_menu_as_handled() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("file", "文件"),
                        ContextMenuItem::new("file/open", "打开"),
                    ])
                    .open(true),
            )
            .unwrap();
        let row = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| node.role == AccessibilityRole::MenuItem)
            .expect("parent virtual menu item");

        assert!(
            context
                .apply_accessibility_action(
                    document(),
                    crate::AccessibilityActionRequest {
                        target: row.id,
                        action: crate::AccessibilityAction::Click,
                    },
                )
                .unwrap()
        );
        assert_eq!(
            context.read(menu, |menu| menu.active_path.clone()).unwrap(),
            vec![Arc::<str>::from("file")]
        );
        assert!(context.read(menu, |menu| menu.open).unwrap());
    }

    #[test]
    fn accessibility_focus_moves_context_menu_highlight() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("open", "打开"),
                        ContextMenuItem::new("edit", "编辑"),
                    ])
                    .open(true),
            )
            .unwrap();
        let row = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| {
                node.role == AccessibilityRole::MenuItem && node.label.as_deref() == Some("编辑")
            })
            .expect("second virtual menu item");
        context.take_system_work();
        assert!(
            context
                .apply_accessibility_action(
                    document(),
                    crate::AccessibilityActionRequest {
                        target: row.id,
                        action: crate::AccessibilityAction::Focus,
                    },
                )
                .unwrap()
        );
        let work = context.take_system_work();
        assert!(work.accessibility.contains(&menu.stable_id()));
        let focused = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| node.id == row.id)
            .expect("focused virtual menu item");
        assert!(focused.focused);
        assert_eq!(
            context.read(menu, |menu| menu.highlighted).unwrap(),
            Some(1)
        );
    }

    #[test]
    fn closing_context_menu_hides_virtual_items_immediately() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([ContextMenuItem::new("open", "打开")])
                    .open(true),
            )
            .unwrap();
        assert!(
            context
                .world()
                .project_accessibility(document())
                .iter()
                .any(|node| node.role == AccessibilityRole::MenuItem)
        );

        context
            .update_component(menu, |menu, _| menu.open = false)
            .unwrap();

        assert!(
            context
                .world()
                .project_accessibility(document())
                .iter()
                .all(|node| node.role != AccessibilityRole::MenuItem)
        );
    }

    #[test]
    fn accessibility_rows_follow_nested_and_filtered_context_menu_items() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("file", "文件"),
                        ContextMenuItem::new("file/open", "打开"),
                        ContextMenuItem::new("file/delete", "删除"),
                        ContextMenuItem::new("edit", "编辑"),
                    ])
                    .active_path(["file"])
                    .searchable(true)
                    .query("删")
                    .open(true),
            )
            .unwrap();
        let nodes = context.world().project_accessibility(document());
        let root = nodes
            .iter()
            .find(|node| node.id == menu.stable_id())
            .expect("context menu semantics");
        assert_eq!(root.children.len(), 1);
        let item = nodes
            .iter()
            .find(|node| node.id == root.children[0])
            .expect("filtered virtual menu item");
        assert_eq!(item.label.as_deref(), Some("删除"));
        let (owner, slot) = crate::decode_virtual_menu_item(item.id).unwrap();
        assert_eq!(owner, menu.stable_id());
        assert_eq!(
            context
                .world()
                .virtual_menu_row_index(menu.stable_id(), slot),
            Some(0)
        );
    }

    /// A search that filters out the rows before one keeps that row's
    /// accessibility node: a screen reader on it stays on the same command
    /// instead of landing on whichever row took its position.
    #[test]
    fn a_filtered_context_menu_row_keeps_its_accessibility_node() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("open", "打开"),
                        ContextMenuItem::new("rename", "重命名"),
                        ContextMenuItem::new("delete", "删除"),
                    ])
                    .searchable(true)
                    .open(true),
            )
            .unwrap();
        let delete_id = |context: &AppContext| {
            context
                .world()
                .project_accessibility(document())
                .into_iter()
                .find(|node| node.label.as_deref() == Some("删除"))
                .expect("delete row")
                .id
        };
        let before = delete_id(&context);
        context
            .update_component(menu, |menu, _| menu.set_query("删"))
            .unwrap();
        assert_eq!(delete_id(&context), before);
        // And the node still activates that row, now the first one shown.
        let (owner, slot) = crate::decode_virtual_menu_item(before).unwrap();
        assert_eq!(context.world().virtual_menu_row_index(owner, slot), Some(0));
    }

    #[test]
    fn context_menu_geometry_reserves_icon_box_and_keeps_iconless_rows() {
        let palette = SemanticPalette::for_appearance(nana_ui_core::ThemeAppearance::Dark);
        let rows = [
            SelectOptionData {
                key: None,
                label: Arc::from("Add"),
                content: None,
                hint: None,
                hint_fill: None,
                disabled: false,
                checked: false,
                icon: Some(Icons::Add),
                image: None,
                accessible_name: None,
                mark: crate::MenuItemMark::Command,
            },
            SelectOptionData {
                key: None,
                label: Arc::from("Rename"),
                content: None,
                hint: None,
                hint_fill: None,
                disabled: false,
                checked: false,
                icon: None,
                image: None,
                accessible_name: None,
                mark: crate::MenuItemMark::Command,
            },
        ];
        let options = context_menu_geometry(
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 80.0,
            },
            None,
            &rows,
            None,
            &palette,
            nana_ui_core::UI_METRICS,
            &Arc::from("搜索操作"),
        )
        .options;
        assert_eq!(options.len(), 2);
        let Some((kind, icon_box, _)) = options[0].icon else {
            panic!("expected Add icon geometry");
        };
        assert_eq!(kind, Icons::Add);
        assert!(icon_box.width > 0.0 && icon_box.height > 0.0);
        assert!(options[0].label.bounds.x >= icon_box.x + icon_box.width);
        assert!(options[0].label.bounds.width > 0.0);
        assert_eq!(options[1].icon, None);
        assert!(options[1].label.bounds.width > 0.0);
        assert!(options[1].label.bounds.height > 0.0);
        assert!(options[1].label.bounds.x < options[0].label.bounds.x);
    }

    #[test]
    fn searchable_context_menu_projects_query_state_and_rows() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0)
                    .items([
                        ContextMenuItem::new("rename", "Rename"),
                        ContextMenuItem::new("delete", "Delete"),
                    ])
                    .searchable(true)
                    .query("del"),
            )
            .unwrap();
        let id = menu.stable_id();
        assert_eq!(
            context.world().text_input(id).map(|state| state.value),
            Some("del")
        );
        assert!(context.world().interaction(id).unwrap().focusable);
        match context.world().widget_visual_as::<MenuSurfaceVisual>(id) {
            Some(MenuSurfaceVisual {
                query: Some(query),
                rows,
                ..
            }) => {
                assert_eq!(query.as_ref(), "del");
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].label.as_ref(), "Delete");
            }
            other => panic!("searchable menu visual: {other:?}"),
        }
    }

    #[test]
    fn context_menu_disabled_items_stay_unselectable() {
        let mut menu = ContextMenu::new(24.0, 36.0).items([
            ContextMenuItem::new("file", "File"),
            ContextMenuItem::new("file/rename", "Rename").disabled(true),
            ContextMenuItem::new("paste", "Paste").disabled(true),
            ContextMenuItem::new("delete", "Delete").danger(true),
        ]);
        assert_eq!(menu.select_index(1), None);
        assert!(menu.open);
        assert!(menu.active_path.is_empty());

        assert_eq!(menu.select_index(0), None);
        assert_eq!(menu.active_path.as_slice(), &[Arc::<str>::from("file")]);
        assert_eq!(menu.select_index(0), None);
        assert!(menu.open);
        assert_eq!(menu.active_path.as_slice(), &[Arc::<str>::from("file")]);
        assert!(menu.back());

        assert_eq!(
            menu.select_index(2),
            Some(ContextMenuEvent::Select(Arc::from("delete")))
        );
        assert!(!menu.open);
    }

    /// Below the point there is no room, above it there is: the surface
    /// flips above it, and is kept inside the viewport across.
    #[test]
    fn anchored_origin_flips_above_the_point_and_clamps_into_the_viewport() {
        let viewport = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 200.0,
            height: 160.0,
        };
        assert_eq!(
            resolve_anchored_origin(
                180.0,
                140.0,
                80.0,
                60.0,
                viewport,
                AnchoredMenuPlacement::BottomStart,
            ),
            (120.0, 80.0)
        );
        // With room below it stays there.
        assert_eq!(
            resolve_anchored_origin(
                20.0,
                20.0,
                80.0,
                60.0,
                viewport,
                AnchoredMenuPlacement::BottomStart,
            ),
            (20.0, 20.0)
        );
    }

    #[test]
    fn hint_region_keeps_its_end_edge_and_stays_clear_of_the_label() {
        let bounds = LayoutBox {
            x: 40.0,
            y: 10.0,
            width: 220.0,
            height: 28.0,
        };
        let style = ComputedStyle::default();
        let palette = SemanticPalette::dark();
        let geometry = |hint: &Arc<str>| {
            let geom = action_menu_item_geometry(
                bounds,
                &Arc::from("复制到剪贴板"),
                Some(hint),
                None,
                false,
                false,
                ControlSize::Medium,
                &style,
                &palette,
                nana_ui_core::UI_METRICS,
                crate::text_width::ChromeTextMeasure::ESTIMATE,
            );
            (geom.label, geom.hint.expect("hint region"))
        };
        let (short_label, short_hint) = geometry(&Arc::from("⌘C"));
        let (long_label, long_hint) = geometry(&Arc::from("Ctrl+Shift+P"));

        for (label, hint) in [(&short_label, &short_hint), (&long_label, &long_hint)] {
            let hint_width =
                crate::text_width::estimated_text_width(hint.content.as_ref(), HINT_TEXT_SIZE);
            assert!((hint.bounds.width - hint_width).abs() < 0.5);
            // End edge stays pinned to the trailing padding edge.
            let hint_end = hint.bounds.x + hint.bounds.width;
            assert!(
                (hint_end
                    - (bounds.x + bounds.width
                        - ControlSize::Medium.padding_x_in(nana_ui_core::UI_METRICS)))
                .abs()
                    < 0.5
            );
            // The label region ends before the hint region begins.
            assert!(label.bounds.x + label.bounds.width <= hint.bounds.x);
        }
        // A wider hint shifts its start further left while the end edge holds.
        assert!(long_hint.bounds.x < short_hint.bounds.x);
    }

    /// `place_in` 的视口是持久属性：筛选或进子级都会按新的行数重新锚定，
    /// 那些重新锚定同样不得把面板放到视口外面去。面板由布局按量出的尺寸放置。
    #[test]
    fn a_placed_menu_stays_inside_its_viewport_after_filtering() {
        let viewport = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 1280.0,
            height: 900.0,
        };
        let items = (0..40)
            .map(|index| ContextMenuItem::new(format!("item{index}"), format!("Item {index}")))
            .collect::<Vec<_>>();
        let mut menu = ContextMenu::new(1200.0, 700.0)
            .items(items)
            .searchable(true);
        menu.place_in(viewport);
        let document = crate::DocumentId::new(1).unwrap();
        let mut cx = crate::framework::AppContext::new();
        // 像应用那样挂在浮层宿主下：根节点总在原点，量不出放置。
        let host = cx
            .create_component(document, crate::OverlayHost::new())
            .unwrap();
        let entity = cx.create_component(document, menu).unwrap();
        cx.append_child(host, entity).unwrap();
        cx.activate_overlay(host, entity).unwrap();
        let laid_out = |cx: &mut crate::framework::AppContext| {
            cx.layout_document(
                document,
                crate::LayoutViewport::new(viewport.width, viewport.height),
            )
            .unwrap();
            cx.world().layout_box(entity.stable_id()).unwrap()
        };
        let inside = |surface: LayoutBox| {
            surface.x >= viewport.x
                && surface.x + surface.width <= viewport.x + viewport.width
                && surface.y >= viewport.y
                && (surface.height > viewport.height
                    || surface.y + surface.height <= viewport.y + viewport.height)
        };
        let first = laid_out(&mut cx);
        assert!(inside(first), "首次放置就落在视口内: {first:?}");

        // 筛选后行数变少、面板变矮，重新锚定仍须留在视口内。
        cx.update_component(entity, |menu, _| menu.set_query("Item 3"))
            .unwrap();
        assert!(cx.read(entity, |menu| menu.visible_items().len()).unwrap() < 40);
        let filtered = laid_out(&mut cx);
        assert!(filtered.height < first.height, "筛选缩短了列表");
        assert!(inside(filtered), "筛选后重新锚定仍在视口内: {filtered:?}");
        // 仍挂在锚点上：一条边贴着锚点的 y，右边收进视口的右缘。
        assert!(
            (filtered.y - 700.0).abs() < 0.01
                || (filtered.y + filtered.height - 700.0).abs() < 0.01,
            "{filtered:?}"
        );
        assert!(
            (filtered.x + filtered.width - viewport.width).abs() < 0.01,
            "{filtered:?}"
        );
    }

    /// Lays `items` out in a 240px column and returns each one's geometry
    /// with its box.
    fn laid_out_items(
        items: Vec<ActionMenuItem>,
    ) -> (AppContext, Vec<(ActionMenuItemGeometry, LayoutBox)>) {
        let mut context = AppContext::new();
        let column = context
            .create_component(
                document(),
                crate::Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(240.0));
                }),
            )
            .unwrap();
        let ids: Vec<_> = items
            .into_iter()
            .map(|item| {
                let item = context.create_component(document(), item).unwrap();
                context.append_child(column, item).unwrap();
                item.stable_id()
            })
            .collect();
        context
            .layout_document(document(), crate::LayoutViewport::new(320.0, 320.0))
            .unwrap();
        let geometry = ids
            .iter()
            .map(|id| {
                (
                    context.world().action_menu_item_geometry(*id).unwrap(),
                    context.world().layout_box(*id).unwrap(),
                )
            })
            .collect();
        (context, geometry)
    }

    #[test]
    fn action_menu_item_picture_takes_the_icon_lane_a_line_box_across() {
        let (context, items) = laid_out_items(vec![
            ActionMenuItem::new("Alice")
                .leading(Icons::Add)
                .leading_image("thumb.alice"),
            ActionMenuItem::new("Nobody").leading_image(""),
            ActionMenuItem::new("Add").leading(Icons::Add),
            ActionMenuItem::new("Plain"),
        ]);
        let theme = context.world().theme();
        let extent = row_image_size(ControlSize::Small, theme.typography());
        let gap = theme.spacing().md;
        let padding = ControlSize::Small.padding_x_in(context.world().theme_metrics());
        let parts = |index: usize| {
            let item = &items[index].0;
            (item.icon, item.image.clone(), item.label.bounds)
        };

        // The picture wins over the icon, sits where the icon would start,
        // centred on the row, and the label follows it.
        let (icon, image, label) = parts(0);
        let row = items[0].1;
        let image = image.expect("picture");
        assert_eq!(icon, None);
        assert_eq!(image.resource.as_str(), "thumb.alice");
        assert_eq!(image.bounds.x, row.x + padding);
        assert_eq!((image.bounds.width, image.bounds.height), (extent, extent));
        assert!(extent > ControlSize::Small.text_size_in(theme.typography()));
        assert_eq!(
            image.bounds.y + extent / 2.0,
            row.y + row.height / 2.0,
            "centred on the row"
        );
        assert_eq!(label.x, image.bounds.x + extent + gap);
        assert_eq!(
            image.placeholder,
            context.world().style_model().palette.subtle.as_rgba_array()
        );

        // An empty slot keeps its circle and its label where a face's would be.
        let (_, empty, empty_label) = parts(1);
        let empty = empty.expect("placeholder");
        assert!(empty.resource.is_empty());
        assert_eq!(empty.bounds.width, extent);
        assert_eq!(empty_label.x, label.x);

        // Rows without a picture lay out as before.
        let (icon, image, icon_label) = parts(2);
        let (icon, icon_box, _) = icon.expect("icon");
        assert_eq!(icon, Icons::Add);
        assert_eq!(image, None);
        assert_eq!(icon_box.x, items[2].1.x + padding);
        assert_eq!(
            icon_label.x,
            icon_box.x + ControlSize::Small.text_size_in(theme.typography()) + gap
        );
        let (icon, image, plain_label) = parts(3);
        assert_eq!((icon, image), (None, None));
        assert_eq!(plain_label.x, items[3].1.x + padding);
        // A picture does not make its row taller.
        assert!(items.iter().all(|(_, row)| row.height == items[3].1.height));
    }

    #[test]
    fn action_menu_item_picture_is_decorative() {
        let mut context = AppContext::new();
        let item = context
            .create_component(
                document(),
                ActionMenuItem::new("Alice").leading_image("thumb.alice"),
            )
            .unwrap();
        let nodes = context.world().project_accessibility(document());
        let node = nodes
            .iter()
            .find(|node| node.id == item.stable_id())
            .expect("item node");
        assert_eq!(node.label.as_deref(), Some("Alice"));
        assert!(
            nodes
                .iter()
                .all(|node| node.role != crate::AccessibilityRole::Image),
            "no image node for the picture"
        );
    }

    #[test]
    fn context_menu_item_picture_projects_into_rows_and_takes_the_icon_lane() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ContextMenu::new(8.0, 12.0).items([
                    ContextMenuItem::new("alice", "Alice").image("thumb.alice"),
                    ContextMenuItem::new("add", "Add").icon(Icons::Add),
                ]),
            )
            .unwrap();
        match context
            .world()
            .widget_visual_as::<MenuSurfaceVisual>(menu.stable_id())
        {
            Some(visual) => {
                assert_eq!(
                    visual.rows[0].image.as_ref().map(TextureSlotName::as_str),
                    Some("thumb.alice")
                );
                assert_eq!(visual.rows[1].image, None);
            }
            other => panic!("context menu visual: {other:?}"),
        }

        let theme = nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Dark);
        let metrics = nana_ui_core::UI_METRICS;
        let palette = SemanticPalette::for_appearance(nana_ui_core::ThemeAppearance::Dark);
        let row = |label: &str, icon: Option<Icon>, image: Option<&str>| SelectOptionData {
            key: None,
            label: Arc::from(label),
            content: None,
            hint: None,
            hint_fill: None,
            disabled: false,
            checked: false,
            icon,
            image: image.map(TextureSlotName::from),
            accessible_name: None,
            mark: crate::MenuItemMark::Command,
        };
        let rows = [
            row("Alice", Some(Icons::Add), Some("thumb.alice")),
            row("Nobody", None, Some("")),
            row("Add", Some(Icons::Add), None),
            row("Plain", None, None),
        ];
        let bounds = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 220.0,
            height: 160.0,
        };
        let options = context_menu_geometry(
            bounds,
            None,
            &rows,
            None,
            &palette,
            metrics,
            &Arc::from("Search"),
        )
        .options;
        let extent = row_image_size(ControlSize::Small, theme.typography());
        let gap = theme.spacing().md;
        let lane = options[3].label.bounds.x;

        let image = options[0].image.clone().expect("picture");
        assert_eq!(options[0].icon, None, "the picture wins over the icon");
        assert_eq!(image.resource.as_str(), "thumb.alice");
        assert_eq!(image.bounds.x, lane);
        assert_eq!((image.bounds.width, image.bounds.height), (extent, extent));
        assert_eq!(
            image.bounds.y + extent / 2.0,
            options[0].bounds.y + options[0].bounds.height / 2.0
        );
        assert_eq!(options[0].label.bounds.x, lane + extent + gap);

        let empty = options[1].image.clone().expect("placeholder");
        assert!(empty.resource.is_empty());
        assert_eq!(options[1].label.bounds.x, options[0].label.bounds.x);

        let (_, icon_box, _) = options[2].icon.expect("icon");
        assert_eq!(options[2].image, None);
        assert_eq!(icon_box.x, lane);
        assert_eq!(
            options[2].label.bounds.x,
            lane + ControlSize::Small.text_size_in(theme.typography()) + gap
        );
        assert_eq!(options[3].image, None);
        assert_eq!(options[3].icon, None);
        assert_eq!(
            lane,
            bounds.x + theme.spacing().xs + ControlSize::Small.padding_x_in(metrics)
        );
    }

    #[test]
    fn action_menu_item_mark_aligns_siblings_and_places_trailing_mark_with_image() {
        let (context, items) = laid_out_items(vec![
            ActionMenuItem::new("Selected").radio(true),
            ActionMenuItem::new("Unselected").radio(false),
            ActionMenuItem::new("Plain"),
            ActionMenuItem::new("Avatar")
                .leading_image("thumb.alice")
                .check(true),
        ]);
        // Radio/check siblings and plain sibling share the same label x because
        // the parent reserves a shared check column.
        let x0 = items[0].0.label.bounds.x;
        let x1 = items[1].0.label.bounds.x;
        let x2 = items[2].0.label.bounds.x;
        assert!((x0 - x1).abs() < 0.5 && (x1 - x2).abs() < 0.5);

        let root_children = context
            .world()
            .node(
                context
                    .world()
                    .parent_id(
                        context
                            .world()
                            .project_accessibility(DocumentId::new(1).unwrap())
                            .iter()
                            .find(|n| n.label.as_deref() == Some("Selected"))
                            .unwrap()
                            .id,
                    )
                    .unwrap(),
            )
            .unwrap()
            .children
            .clone();
        let theme = context.world().theme();
        let palette = &context.world().style_model().palette;

        // Radio(true) draws leading check icon; Radio(false) draws none.
        let v0 = context
            .world()
            .widget_visual_as::<ActionMenuItemVisual>(root_children[0])
            .unwrap();
        let m0 = v0
            .mark_region(
                root_children[0],
                context.world(),
                items[0].1,
                palette,
                theme,
            )
            .expect("selected radio mark");
        assert_eq!(m0.content.as_str(), "✓");
        assert!(m0.bounds.x < items[0].0.label.bounds.x);

        let v1 = context
            .world()
            .widget_visual_as::<ActionMenuItemVisual>(root_children[1])
            .unwrap();
        assert!(
            v1.mark_region(
                root_children[1],
                context.world(),
                items[1].1,
                palette,
                theme
            )
            .is_none()
        );

        // Item with leading_image places its active check mark on the trailing edge.
        let v3 = context
            .world()
            .widget_visual_as::<ActionMenuItemVisual>(root_children[3])
            .unwrap();
        let m3 = v3
            .mark_region(
                root_children[3],
                context.world(),
                items[3].1,
                palette,
                theme,
            )
            .expect("trailing check mark");
        assert!(m3.bounds.x > items[3].0.label.bounds.x);

        // ActionMenu::dropdown_trigger configures a labelled chevron trigger.
        let menu = crate::ActionMenu::new().dropdown_trigger("Devices");
        assert_eq!(menu.popover.trigger.as_ref(), "Devices");
        assert_eq!(menu.popover.trigger_icon, Some(Icons::ChevronDown));
        assert!(menu.popover.trigger_labelled);
    }

    #[test]
    fn context_menu_overflow_caps_scrolls_culls_a11y_paints_and_resets() {
        let viewport = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 480.0,
            height: 260.0,
        };
        let mut items: Vec<ContextMenuItem> = (0..30)
            .map(|i| ContextMenuItem::new(format!("item-{i}"), format!("Item {i}")))
            .collect();
        items.push(ContextMenuItem::new("sub/one", "Sub One"));
        items.push(ContextMenuItem::new("sub/two", "Sub Two"));
        let mut menu_props = ContextMenu::new(100.0, 180.0).searchable(true).items(items);
        menu_props.place_in(viewport);

        let mut context = AppContext::new();
        let doc = document();
        let host = context
            .create_component(doc, crate::OverlayHost::new())
            .unwrap();
        let menu = context.create_component(doc, menu_props).unwrap();
        context.append_child(host, menu).unwrap();
        context.activate_overlay(host, menu).unwrap();
        context
            .layout_document(
                doc,
                crate::LayoutViewport::new(viewport.width, viewport.height),
            )
            .unwrap();
        context.advance_animations(std::time::Duration::from_millis(500));

        let geometry = context
            .world()
            .menu_surface_geometry(menu.stable_id())
            .expect("context menu geometry");
        assert!(geometry.surface.height <= viewport.height);
        assert!(geometry.max_scroll > 0.0, "{geometry:?}");
        assert!(geometry.viewport.height > 0.0);
        assert!(geometry.scrollbar.is_some());

        // Virtual a11y nodes only expose rows intersecting the viewport.
        let a11y_labels = |ctx: &AppContext| -> Vec<(String, LayoutBox)> {
            ctx.world()
                .project_accessibility(doc)
                .into_iter()
                .filter(|n| n.role == AccessibilityRole::MenuItem)
                .map(|n| (n.label.unwrap_or_default().to_string(), n.bounds))
                .collect()
        };
        let initial_a11y = a11y_labels(&context);
        assert!(
            initial_a11y.iter().all(|(_, b)| {
                b.y >= geometry.viewport.y - 0.5
                    && b.y + b.height <= geometry.viewport.y + geometry.viewport.height + 0.5
            }),
            "a11y nodes must stay inside menu viewport: {initial_a11y:?}"
        );
        assert!(
            !initial_a11y.iter().any(|(l, _)| l == "Item 29"),
            "offscreen last item must be culled at scroll 0"
        );

        use crate::framework::EditableText;
        use crate::widget_visual::WidgetVisual;
        // Paint emits clipped row ops and CONTEXT_MENU_SCROLLBAR ops.
        let visual = context
            .world()
            .widget_visual_as::<MenuSurfaceVisual>(menu.stable_id())
            .expect("MenuSurfaceVisual");
        let theme = context.world().node_theme(menu.stable_id());
        let bounds = context.world().layout_box(menu.stable_id()).unwrap();
        let style = context.world().computed_style(menu.stable_id()).unwrap();
        let source_style = context.world().node_style(menu.stable_id()).unwrap();
        let paint_out = visual.paint(&crate::WidgetPaintCtx {
            id: menu.stable_id(),
            world: context.world(),
            bounds,
            content: bounds,
            style,
            source_style,
            style_model: theme.style_model(),
            theme,
            chrome_radii: nana_ui_core::ChromeRadii::default(),
        });
        assert!(
            paint_out
                .ops
                .iter()
                .any(|op| op.rounded_extra_clip.is_some()),
            "menu rows should carry rounded_extra_clip when overflowing"
        );
        let scrollbar_thumb_slot = crate::widget_collection_slot(crate::CONTEXT_MENU_SCROLLBAR, 1);
        assert!(
            paint_out
                .ops
                .iter()
                .any(|op| op.slot == scrollbar_thumb_slot),
            "overflowing ContextMenu should emit CONTEXT_MENU_SCROLLBAR thumb op"
        );

        // Focusing an offscreen row reveals it in both geometry and a11y nodes.
        assert!(context.focus_context_menu_index(menu, 29).unwrap());
        let revealed = context
            .world()
            .menu_surface_geometry(menu.stable_id())
            .unwrap();
        assert!(revealed.scroll > 0.0);
        let row29 = revealed.options[29].bounds;
        assert!(
            row29.y >= revealed.viewport.y - 0.5
                && row29.y + row29.height <= revealed.viewport.y + revealed.viewport.height + 0.5
        );
        let revealed_a11y = a11y_labels(&context);
        assert!(revealed_a11y.iter().any(|(l, _)| l == "Item 29"));

        // Query edits (via EditableText & set_query), submenu entry, back, and open reset scroll.
        context
            .update_component(menu, |m, _| {
                EditableText::replace_selection(m, "Item 2");
            })
            .unwrap();
        assert_eq!(context.read(menu, |m| m.scroll.offset).unwrap(), None);
        context
            .update_component(menu, |m, _| {
                m.set_query("");
                m.scroll.offset = Some(40.0);
                let sub_idx = m
                    .visible_items()
                    .iter()
                    .position(|item| item.value.as_ref() == "sub")
                    .expect("sub group");
                let _ = m.select_index(sub_idx);
            })
            .unwrap();
        assert_eq!(context.read(menu, |m| m.scroll.offset).unwrap(), None);
        context
            .update_component(menu, |m, _| {
                m.scroll.offset = Some(20.0);
                assert!(m.back());
            })
            .unwrap();
        assert_eq!(context.read(menu, |m| m.scroll.offset).unwrap(), None);
        context
            .update_component(menu, |m, _| {
                m.scroll.offset = Some(30.0);
            })
            .unwrap();
        let reopened = ContextMenu::new(100.0, 180.0).open(false);
        assert_eq!(reopened.scroll.offset, None);
        context
            .update_component(menu, |m, _| {
                *m = std::mem::replace(m, ContextMenu::new(0.0, 0.0)).open(false);
            })
            .unwrap();
        assert_eq!(context.read(menu, |m| m.scroll.offset).unwrap(), None);
    }
}
