use std::sync::Arc;

use crate::Icons;
#[cfg(test)]
use nana_ui_core::UI_METRICS;
use nana_ui_core::{
    FlexDirection, Icon, LengthSpec, OverflowSpec, PopoverAlignment, PopoverPlacement,
    PositionSpec, SemanticColorRole, StyleModelRef, UI_BASE_TEXT_SIZE,
};

use crate::view_components::project_common;
use crate::widget_visual::push_component_image;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, CONTEXT_MENU_BACKGROUNDS,
    CONTEXT_MENU_HINTS, CONTEXT_MENU_ICONS, CONTEXT_MENU_IMAGE_BACKDROPS, CONTEXT_MENU_IMAGES,
    CONTEXT_MENU_LABELS, CONTEXT_MENU_SCROLLBAR, ComponentElevation, ComponentTextRegion,
    ComponentTriggerSurface, ComputedStyle, InteractionState, LayoutBox, MenuSurfaceKind,
    MutationQueue, NodeKind, NodeStyle, SelectMenuScroll, SelectOptionData, SelectOptionGeometry,
    StableNodeId, TRIGGERED_OVERLAY_SURFACE_SLOT, TextHorizontalAlignment, TextVerticalAlignment,
    TriggeredMenuOverlay, UiWorld, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetGlyph,
    WidgetIcon, WidgetPaintCtx, WidgetPaintOp, WidgetPaintOutput, WidgetQuad, WidgetTaggedOp,
    WidgetText, WidgetVisual, widget_collection_slot,
};

pub const POPOVER_WIDTH: f32 = 240.0;
const POPOVER_PADDING: f32 = nana_ui_core::space::LG;
const POPOVER_GAP: f32 = nana_ui_core::space::SM;
pub const ACTION_MENU_WIDTH: f32 = 200.0;
const ACTION_MENU_GAP: f32 = nana_ui_core::space::XS;
pub const MENU_MIN_WIDTH: f32 = 120.0;
#[cfg(test)]
const ACTION_MENU_PADDING: f32 = nana_ui_core::space::XS;
/// Indentation per tree level, shared by `TreeView` and sidebar tree rows.
pub const TREE_DEPTH_STEP: f32 = nana_ui_core::space::XL;
/// The `z-index` an open Popover, ActionMenu or HoverCard stacks at: its
/// content is viewport-fixed at this level in the root stacking context, and
/// its surface paints and takes the pointer there too, above the page.
pub use nana_ui_scene_ir::{MENU_OVERLAY_Z_INDEX, TOP_LAYER_Z_INDEX};
/// The trigger is a real button, so it matches the compact control height
/// rather than hugging its glyphs.
#[cfg(test)]
pub(crate) const TRIGGER_HEIGHT: f32 = UI_METRICS.compact_control_height;
/// Icon triggers draw the standard control glyph size, centered in the chrome.
pub const TRIGGER_ICON_SIZE: f32 = UI_BASE_TEXT_SIZE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopoverToggled {
    pub open: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PopoverClosed;

/// In-flow trigger with an optional surface painted below it.
///
/// The trigger is the popover's own node: it takes the press, the focus and
/// Enter / Space, and the surface hangs off it. It shows a label
/// ([`Popover::trigger`]), a glyph ([`Popover::trigger_icon`]), or content of
/// the application's ([`Popover::trigger_content`], a view's `.trigger(..)`
/// slot): a row the trigger lays out inside its chrome — an icon, a label and
/// a count — while the popover stays the control.
#[derive(Debug, Clone, PartialEq)]
pub struct Popover {
    /// Text trigger label, or the accessible name when [`Popover::trigger_icon`]
    /// or [`Popover::trigger_content`] draws the trigger instead.
    pub trigger: Arc<str>,
    /// Spoken name when [`Self::trigger`] is too short. Empty keeps the trigger.
    pub accessible_name: Arc<str>,
    /// Leading glyph before the trigger label (centered when unlabelled).
    pub trigger_icon: Option<Icon>,
    /// Trailing glyph after [`Self::trigger`] on a labelled trigger (for example `Icons::ChevronDown`).
    pub trigger_trailing_icon: Option<Icon>,
    /// A child that draws the trigger. It stays shown while the surface is
    /// closed and is not one of the surface's items; it is display only (the
    /// press goes to the popover), so it holds no control of its own.
    pub trigger_content: Option<StableNodeId>,
    pub open: bool,
    pub placement: PopoverPlacement,
    pub alignment: PopoverAlignment,
    pub gap: f32,
    pub width: f32,
    pub padding: f32,
    /// Standard default spacing; numeric setters clear the binding.
    pub gap_theme: Option<nana_ui_core::SpacingStep>,
    pub padding_theme: Option<nana_ui_core::SpacingStep>,
    pub close_on_escape: bool,
    pub close_on_outside: bool,
    /// Resting trigger has no fill and no border. Hover, press and the open
    /// state still wash the trigger so the hit target stays visible. Off by
    /// default: a trigger keeps the raised menu-button chrome.
    pub bare_trigger: bool,
    /// Use the shared 24px target when this popover has an icon trigger.
    pub compact_trigger: bool,
    /// An icon trigger's glyph size in logical pixels; `None` keeps the
    /// standard glyph. See [`Self::trigger_icon_size`].
    pub trigger_icon_size: Option<f32>,
    /// What the application writes over the trigger's own style while the
    /// popover has a trigger. Each field it sets replaces the recipe's and
    /// the rest stay the recipe's: the hover and press washes, the open
    /// state's, a compact trigger's fit. A radius it writes is the
    /// trigger's corners. See [`Self::trigger_style`].
    pub trigger_style: Option<NodeStyle>,
    /// Paint the trigger as this [`nana_ui_core::ButtonKind`] of the theme's
    /// button recipe (resting fill, ink, hover and press) instead of the menu
    /// button chrome; `None` keeps the chrome. See [`Self::trigger_tool`].
    pub trigger_kind: Option<nana_ui_core::ButtonKind>,
    /// Show [`Self::trigger`] beside [`Self::trigger_icon`] instead of only
    /// speaking it. See [`Self::trigger_tool`].
    pub trigger_labelled: bool,
    /// Visual mounting scope for the floating popover surface and its items
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]). The in-flow
    /// trigger always remains in its ancestor chain.
    pub overlay_mount: nana_ui_core::OverlayMount,
    /// Optional hover-intent dwell before opening on pointer hover (`None`
    /// keeps click-only behavior). Click-to-toggle remains active in both modes.
    pub hover_open_delay: Option<std::time::Duration>,
    /// Grace delay after the pointer leaves both trigger and hanging surface
    /// before a hover-opened popover closes.
    pub hover_close_delay: std::time::Duration,
    /// Temporarily suppress hover-intent opening (for example during an active
    /// drag or fast pointer flick) without disabling click activation.
    pub hover_suppressed: bool,
    /// Maximum pointer speed (in logical px/s) permitted to arm hover-intent
    /// opening. Faster flicks across the trigger defer opening until the
    /// pointer settles below this threshold (`None` disables velocity gating).
    pub hover_flick_velocity: Option<f32>,
    /// Whether activating the trigger toggles `open` (default `true`). When
    /// `false`, activating emits [`crate::Activate`] on the trigger and closes any
    /// currently open hover-intent surface instead of toggling it open on click.
    pub toggle_on_activate: bool,
    /// Omit the outer popup card fill, border, and shadow so child items can
    /// float as independent capsules directly over the scene.
    pub bare_surface: bool,
    /// Minimum margin between the hanging surface and the viewport edges when
    /// anchored (default `0.0`).
    pub viewport_inset: f32,
    /// Size the hanging surface to its widest item instead of [`Self::width`].
    /// See [`Self::fit_content`](fn@Self::fit_content).
    pub fit_content: bool,
}

impl Popover {
    pub fn new() -> Self {
        Self {
            trigger: Arc::from(""),
            accessible_name: Arc::from(""),
            trigger_icon: None,
            trigger_trailing_icon: None,
            trigger_content: None,
            open: false,
            placement: PopoverPlacement::Bottom,
            alignment: PopoverAlignment::Center,
            gap: POPOVER_GAP,
            width: POPOVER_WIDTH,
            padding: POPOVER_PADDING,
            gap_theme: Some(nana_ui_core::SpacingStep::Sm),
            padding_theme: Some(nana_ui_core::SpacingStep::Lg),
            close_on_escape: true,
            close_on_outside: true,
            bare_trigger: false,
            compact_trigger: false,
            trigger_icon_size: None,
            trigger_style: None,
            trigger_kind: None,
            trigger_labelled: false,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            hover_open_delay: None,
            hover_close_delay: std::time::Duration::from_millis(
                crate::hover_card::DEFAULT_CLOSE_DELAY_MS,
            ),
            hover_suppressed: false,
            hover_flick_velocity: None,
            toggle_on_activate: true,
            bare_surface: false,
            viewport_inset: 0.0,
            fit_content: false,
        }
    }

    pub fn trigger(mut self, trigger: impl Into<Arc<str>>) -> Self {
        self.trigger = trigger.into();
        self
    }

    /// Style the trigger: `style`'s fields are written over the trigger's
    /// recipe, which keeps everything `style` leaves unset — set only a
    /// width, and the trigger still washes on hover and press. The hanging
    /// surface keeps [`Self::width`] and [`Self::padding`].
    pub fn trigger_style(mut self, style: NodeStyle) -> Self {
        self.trigger_style = Some(style);
        self
    }

    /// Speak `name` while the trigger still paints [`Self::trigger`].
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.accessible_name = name.into();
        self
    }

    /// Icon trigger with an accessible name; the glyph is drawn centered in a
    /// square chrome instead of riding the label's text metrics.
    pub fn trigger_icon(mut self, icon: Icon, label: impl Into<Arc<str>>) -> Self {
        self.trigger = label.into();
        self.trigger_icon = Some(icon);
        self
    }

    /// Draw the trigger with the child `content` (already a child of the
    /// popover, or placed by a view's `.trigger(..)` slot); `trigger` stays
    /// its accessible name.
    pub fn trigger_content(mut self, content: StableNodeId) -> Self {
        self.trigger_content = Some(content);
        self
    }

    /// Draw an icon trigger's glyph `size` logical pixels square, so it can
    /// match the [`crate::IconButton::icon_size`] of the tools beside it. The
    /// trigger's box is unchanged. A size that is not finite or below zero is
    /// ignored.
    pub fn trigger_icon_size(mut self, size: f32) -> Self {
        if size.is_finite() && size >= 0.0 {
            self.trigger_icon_size = Some(size);
        }
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.open = open;
        self
    }

    pub fn placement(mut self, placement: PopoverPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn alignment(mut self, alignment: PopoverAlignment) -> Self {
        self.alignment = alignment;
        self
    }

    pub fn gap(mut self, gap: f32) -> Self {
        self.gap = gap.max(0.0);
        self.gap_theme = None;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(MENU_MIN_WIDTH);
        self
    }

    pub fn padding(mut self, padding: f32) -> Self {
        self.padding = padding.max(0.0);
        self.padding_theme = None;
        self
    }

    pub fn close_on_escape(mut self, enabled: bool) -> Self {
        self.close_on_escape = enabled;
        self
    }

    pub fn close_on_outside(mut self, enabled: bool) -> Self {
        self.close_on_outside = enabled;
        self
    }

    /// Drop the trigger's resting fill and border. Hover, press and open still
    /// wash it. The hanging surface is unchanged.
    pub fn bare_trigger(mut self, bare: bool) -> Self {
        self.bare_trigger = bare;
        self
    }

    /// Paint the trigger as `kind` of the button recipe; see
    /// [`Self::trigger_kind`](field@Self::trigger_kind).
    pub fn trigger_kind(mut self, kind: nana_ui_core::ButtonKind) -> Self {
        self.trigger_kind = Some(kind);
        self
    }

    /// A heading's labelled tool that opens this menu: `icon` and `label`
    /// side by side in a [`crate::Button::tool`]'s box, painted as `kind`.
    pub fn trigger_tool(
        mut self,
        icon: Icon,
        label: impl Into<Arc<str>>,
        kind: nana_ui_core::ButtonKind,
    ) -> Self {
        self.trigger = label.into();
        self.trigger_icon = Some(icon);
        self.trigger_kind = Some(kind);
        self.trigger_labelled = true;
        self.compact_trigger = true;
        self
    }

    /// Picker trigger: optional leading icon, `label`, and a trailing
    /// `Icons::ChevronDown` in a compact button painted as `kind`.
    pub fn trigger_picker(
        mut self,
        leading_icon: Option<Icon>,
        label: impl Into<Arc<str>>,
        kind: nana_ui_core::ButtonKind,
    ) -> Self {
        self.trigger = label.into();
        self.trigger_icon = leading_icon;
        self.trigger_trailing_icon = Some(Icons::ChevronDown);
        self.trigger_kind = Some(kind);
        self.trigger_labelled = true;
        self.compact_trigger = true;
        self
    }

    /// Trailing glyph drawn after [`Self::trigger`] on a labelled trigger.
    pub fn trigger_trailing_icon(mut self, icon: Option<Icon>) -> Self {
        self.trigger_trailing_icon = icon;
        self
    }

    /// Fit an icon trigger into a 24×24 logical-pixel heading tool. A
    /// custom-content trigger instead takes exactly its content's box, with
    /// no inset and no fixed height. Text triggers retain their regular
    /// layout.
    pub fn compact_trigger(mut self, compact: bool) -> Self {
        self.compact_trigger = compact;
        self
    }

    /// Set where the floating popover surface mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    /// Enable hybrid hover-intent opening after `delay` (`None` restores
    /// click-only behavior). Click-to-toggle remains active either way.
    pub fn hover_open_delay(mut self, delay: Option<std::time::Duration>) -> Self {
        self.hover_open_delay = delay;
        self
    }

    /// Grace period after leaving trigger and surface before a hover-opened
    /// popover closes.
    pub fn hover_close_delay(mut self, delay: std::time::Duration) -> Self {
        self.hover_close_delay = delay;
        self
    }

    /// Suppress hover-intent opening while keeping click-to-toggle available.
    pub fn hover_suppressed(mut self, suppressed: bool) -> Self {
        self.hover_suppressed = suppressed;
        self
    }

    /// Suppress hover-intent opening while pointer speed exceeds
    /// `max_px_per_sec` logical pixels/second.
    pub fn hover_flick_velocity(mut self, max_px_per_sec: Option<f32>) -> Self {
        self.hover_flick_velocity =
            max_px_per_sec.filter(|v| v.is_finite() && *v >= f32::default());
        self
    }

    /// Whether activating the trigger toggles `open` (default `true`). Set to
    /// `false` for hover-submenu triggers whose click runs a primary action and
    /// closes any open hover menu instead of toggling the submenu.
    pub fn toggle_on_activate(mut self, toggle: bool) -> Self {
        self.toggle_on_activate = toggle;
        self
    }

    /// Omit the outer popup card fill, border, and shadow so child items can
    /// float as independent capsules directly over the scene.
    pub fn bare_surface(mut self, bare: bool) -> Self {
        self.bare_surface = bare;
        self
    }

    /// Make the hanging surface as wide as its widest item needs (icon,
    /// label, hint and check column), never narrower than the smallest menu
    /// and never wider than the window. [`Self::width`] is ignored while set.
    pub fn fit_content(mut self, fit: bool) -> Self {
        self.fit_content = fit;
        self
    }

    /// Keep anchored surfaces at least `inset` px inside the viewport edges.
    pub fn viewport_inset(mut self, inset: f32) -> Self {
        self.viewport_inset = if inset.is_finite() {
            inset.max(0.0)
        } else {
            0.0
        };
        self
    }
}

impl Default for Popover {
    fn default() -> Self {
        Self::new()
    }
}

static POPOVER_OUTSIDE_PRESS: crate::framework::OutsidePressHook =
    crate::framework::OutsidePressHook {
        rank: 0,
        consume_on_dismiss: true,
        handle: AppContext::dismiss_popovers_outside,
    };

static POPOVER_OVERLAY: crate::framework::OverlayBehavior = crate::framework::OverlayBehavior {
    open_hover_card: Some(AppContext::open_hover_popover),
    close_hover_card: Some(AppContext::close_hover_popover),
    ..crate::framework::OverlayBehavior::EMPTY
};

pub(crate) fn install_popover_capabilities(caps: &mut crate::framework::CapabilityRegistry) {
    caps.add_outside_press(&POPOVER_OUTSIDE_PRESS);
    caps.add_overlay_escape(AppContext::dismiss_popovers_on_escape);
    caps.set_overlay_scope_dismiss(AppContext::close_open_popovers_within);
    caps.add_open_menu_navigator(|cx, doc, key, _| cx.navigate_submenu(doc, key));
    caps.add_open_menu_navigator(|cx, doc, key, _| cx.navigate_open_action_menu(doc, key));
    caps.add_hover_move(AppContext::hover_submenus);
    caps.add_frame_ticker(AppContext::settle_submenu_aims);
    caps.add_frame_ticker(|cx, _| {
        cx.sweep_hover_cards();
        Vec::new()
    });
}

impl crate::ComponentView for Popover {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::POPOVER.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(install_popover_capabilities),
        assembler: Some(crate::AppContext::assemble_triggered_menu_scroll::<Self>),
        slot_assembler: Some(crate::AppContext::assemble_triggered_menu_scroll::<Self>),
        activation: Some(crate::AppContext::activate_popover),
        activate_at: Some(crate::AppContext::activate_popover_at),
        lifecycle: Some(crate::AppContext::settle_popover),
        overlay: Some(&POPOVER_OVERLAY),
        ..crate::TypeBehavior::NONE
    };

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "popover".into(),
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
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_BUTTON)
    }

    /// Items attach and detach under the open surface, so the anchored
    /// projection must re-run with them to keep the origin math current.
    fn wants_child_reproject() -> bool {
        true
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_menu_surface(
            id,
            world,
            mutations,
            MenuSurfaceKind::Popover,
            Some(Arc::clone(&self.trigger)).filter(|value| !value.is_empty()),
            self.trigger_icon,
            self.trigger_icon_size,
            self.trigger_content,
            self.open,
            self.width,
            self.padding_theme.map_or(self.padding, |step| {
                world.node_theme(id).spacing().resolve(step)
            }),
            self.gap_theme.map_or(self.gap, |step| {
                world.node_theme(id).spacing().resolve(step)
            }),
            self.placement,
            self.alignment,
            "popover",
            self.bare_trigger,
            self.compact_trigger,
            &self.accessible_name,
            self.trigger_style.as_ref(),
            TriggerTool {
                kind: self.trigger_kind,
                labelled: self.trigger_labelled,
                trailing_icon: self.trigger_trailing_icon,
                fit_content: self.fit_content,
                submenu: false,
            },
            false,
            self.overlay_mount,
            self.hover_open_delay.is_some(),
            self.bare_surface,
            self.viewport_inset,
        );
    }
}

/// Trigger-bound action menu. Same surface as Popover with start alignment.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionMenu {
    pub popover: Popover,
    pub disabled: bool,
    /// The trigger is a row of the menu this one is in, and the surface
    /// opens beside it. See [`Self::submenu`](fn@Self::submenu).
    pub submenu: bool,
}

impl ActionMenu {
    pub fn new() -> Self {
        let default_padding = nana_ui_core::MenuRecipe::DEFAULT.surface_padding;
        let mut popover = Popover::new()
            .alignment(PopoverAlignment::Start)
            .gap(ACTION_MENU_GAP)
            .width(ACTION_MENU_WIDTH)
            .padding(nana_ui_core::SpacingTokens::DEFAULT.resolve(default_padding));
        popover.gap_theme = Some(nana_ui_core::SpacingStep::Xs);
        popover.padding_theme = Some(default_padding);
        Self {
            popover,
            disabled: false,
            submenu: false,
        }
    }

    /// A menu that opens beside its row in another menu: place it among the
    /// items of an [`ActionMenu`] or a [`crate::AnchoredActionMenu`]. The
    /// row draws `icon` and `label` as an [`crate::ActionMenuItem`] does,
    /// with a chevron at its end. The surface fits its content, lines its
    /// first item up with the row, and flips to the other side when the
    /// window has no room.
    ///
    /// The pointer opens it by resting on the row and closes it by moving to
    /// another row of the same menu; on the way across to the open surface
    /// the rows it passes over do not take it. Right Arrow, Enter and Space
    /// open it and focus its first item; Left Arrow and Escape close only
    /// this level and give focus back to the row. Choosing an item closes
    /// every level.
    pub fn submenu(icon: Option<Icon>, label: impl Into<Arc<str>>) -> Self {
        let mut menu = Self::new();
        menu.submenu = true;
        menu.popover.trigger = label.into();
        menu.popover.trigger_icon = icon;
        menu.popover.trigger_trailing_icon = Some(Icons::ChevronRight);
        menu.popover.trigger_labelled = true;
        menu.popover.placement = PopoverPlacement::Right;
        menu.popover.fit_content = true;
        menu
    }

    /// What a submenu's row and the menu it opens are called.
    pub(crate) fn submenu_name(&self) -> Arc<str> {
        if self.popover.accessible_name.is_empty() {
            Arc::clone(&self.popover.trigger)
        } else {
            Arc::clone(&self.popover.accessible_name)
        }
    }

    /// Make the surface as wide as its widest item; see
    /// [`Popover::fit_content`].
    pub fn fit_content(mut self, fit: bool) -> Self {
        self.popover = self.popover.fit_content(fit);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self.popover.open &= !disabled;
        self
    }

    pub fn trigger(mut self, trigger: impl Into<Arc<str>>) -> Self {
        self.popover = self.popover.trigger(trigger);
        self
    }

    /// Speak `name` while the trigger still paints its visible label.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        self.popover = self.popover.accessible_name(name);
        self
    }

    pub fn trigger_icon(mut self, icon: Icon, label: impl Into<Arc<str>>) -> Self {
        self.popover = self.popover.trigger_icon(icon, label);
        self
    }

    /// The icon trigger's glyph size; see [`Popover::trigger_icon_size`].
    pub fn trigger_icon_size(mut self, size: f32) -> Self {
        self.popover = self.popover.trigger_icon_size(size);
        self
    }

    pub fn open(mut self, open: bool) -> Self {
        self.popover.open = open && !self.disabled;
        self
    }

    pub fn placement(mut self, placement: PopoverPlacement) -> Self {
        self.popover = self.popover.placement(placement);
        self
    }

    pub fn alignment(mut self, alignment: PopoverAlignment) -> Self {
        self.popover = self.popover.alignment(alignment);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.popover = self.popover.width(width);
        self
    }

    pub fn bare_trigger(mut self, bare: bool) -> Self {
        self.popover = self.popover.bare_trigger(bare);
        self
    }

    /// Use the same compact icon target as [`crate::IconButton::compact`].
    pub fn compact_trigger(mut self, compact: bool) -> Self {
        self.popover = self.popover.compact_trigger(compact);
        self
    }

    /// Style the trigger over its recipe; see [`Popover::trigger_style`].
    pub fn trigger_style(mut self, style: NodeStyle) -> Self {
        self.popover = self.popover.trigger_style(style);
        self
    }

    /// Paint the trigger as `kind`; see [`Popover::trigger_kind`].
    pub fn trigger_kind(mut self, kind: nana_ui_core::ButtonKind) -> Self {
        self.popover = self.popover.trigger_kind(kind);
        self
    }

    /// A heading's labelled tool; see [`Popover::trigger_tool`].
    pub fn trigger_tool(
        mut self,
        icon: Icon,
        label: impl Into<Arc<str>>,
        kind: nana_ui_core::ButtonKind,
    ) -> Self {
        self.popover = self.popover.trigger_tool(icon, label, kind);
        self
    }

    /// Compact picker trigger: optional leading icon, `label`, and trailing
    /// `Icons::ChevronDown`, painted as [`nana_ui_core::ButtonKind::Menu`]
    /// by default (use [`Self::trigger_kind`] to override).
    pub fn picker_trigger(
        mut self,
        leading_icon: Option<Icon>,
        label: impl Into<Arc<str>>,
    ) -> Self {
        self.popover =
            self.popover
                .trigger_picker(leading_icon, label, nana_ui_core::ButtonKind::Menu);
        self
    }

    /// Trailing glyph drawn after the label on a labelled trigger.
    pub fn trigger_trailing_icon(mut self, icon: Option<Icon>) -> Self {
        self.popover = self.popover.trigger_trailing_icon(icon);
        self
    }

    /// Set where the floating menu surface mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.popover = self.popover.overlay_mount(mount);
        self
    }

    /// Keep anchored surfaces at least `inset` px inside the viewport edges.
    pub fn viewport_inset(mut self, inset: f32) -> Self {
        self.popover = self.popover.viewport_inset(inset);
        self
    }
}

impl Default for ActionMenu {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::ComponentView for ActionMenu {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::ACTION_MENU.type_id);

    fn wants_metrics_reproject() -> bool {
        true
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_MENU
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_BUTTON)
    }

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        capabilities: Some(install_popover_capabilities),
        assembler: Some(crate::AppContext::assemble_triggered_menu_scroll::<Self>),
        slot_assembler: Some(crate::AppContext::assemble_triggered_menu_scroll::<Self>),
        activation: Some(crate::AppContext::activate_action_menu),
        activate_at: Some(crate::AppContext::activate_action_menu_at),
        lifecycle: Some(crate::AppContext::settle_action_menu),
        ..crate::TypeBehavior::NONE
    };

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "action-menu".into(),
        }
    }

    /// Items attach and detach under the open surface, so the anchored
    /// projection must re-run with them to keep the origin math current.
    fn wants_child_reproject() -> bool {
        true
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let node_theme = world.node_theme(id);
        let padding = self
            .popover
            .padding_theme
            .map_or(self.popover.padding, |_| {
                node_theme
                    .spacing()
                    .resolve(node_theme.recipes().menu().surface_padding)
            });
        project_menu_surface(
            id,
            world,
            mutations,
            MenuSurfaceKind::ActionMenu,
            Some(Arc::clone(&self.popover.trigger)).filter(|value| !value.is_empty()),
            self.popover.trigger_icon,
            self.popover.trigger_icon_size,
            self.popover.trigger_content,
            self.popover.open,
            self.popover.width,
            padding,
            self.popover
                .gap_theme
                .map_or(self.popover.gap, |step| node_theme.spacing().resolve(step)),
            self.popover.placement,
            self.popover.alignment,
            "action-menu",
            self.popover.bare_trigger,
            self.popover.compact_trigger,
            &self.popover.accessible_name,
            self.popover.trigger_style.as_ref(),
            TriggerTool {
                kind: self.popover.trigger_kind,
                labelled: self.popover.trigger_labelled,
                trailing_icon: self.popover.trigger_trailing_icon,
                fit_content: self.popover.fit_content,
                submenu: self.submenu,
            },
            self.disabled,
            self.popover.overlay_mount,
            false,
            false,
            self.popover.viewport_inset,
        );
    }
}

/// How a trigger stands in as a heading's tool (its button kind and whether
/// it shows its label beside its glyph) or as a row of another menu.
#[derive(Debug, Clone, Copy, Default)]
pub struct TriggerTool {
    pub kind: Option<nana_ui_core::ButtonKind>,
    pub labelled: bool,
    pub trailing_icon: Option<Icon>,
    /// The hanging surface takes its items' width.
    pub fit_content: bool,
    /// The trigger is a row of the menu around it.
    pub submenu: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn project_menu_surface(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    kind: MenuSurfaceKind,
    trigger: Option<Arc<str>>,
    trigger_icon: Option<Icon>,
    trigger_icon_size: Option<f32>,
    trigger_content: Option<StableNodeId>,
    open: bool,
    width: f32,
    padding: f32,
    gap: f32,
    placement: PopoverPlacement,
    alignment: PopoverAlignment,
    label: &str,
    bare_trigger: bool,
    compact_trigger: bool,
    accessible_name: &Arc<str>,
    trigger_style: Option<&NodeStyle>,
    tool: TriggerTool,
    disabled: bool,
    overlay_mount: nana_ui_core::OverlayMount,
    hover_bridge: bool,
    bare_surface: bool,
    viewport_inset: f32,
) {
    let open = world.project_menu_presence(id, open && !disabled, mutations);
    // A child that draws the trigger only counts while it is one.
    let trigger_content = trigger_content.filter(|content| world.parent_id(*content) == Some(id));
    let has_trigger = trigger.is_some() || trigger_icon.is_some() || trigger_content.is_some();
    let desired_mount = (!has_trigger && open).then_some(overlay_mount);
    if world.overlay_mount(id) != desired_mount {
        mutations.set_overlay_mount(id, desired_mount);
    }
    let has_label =
        trigger_content.is_none() && trigger.as_deref().is_some_and(|label| !label.is_empty());
    let has_leading = trigger_icon.is_some() && tool.labelled && has_label;
    let has_trailing = tool.trailing_icon.is_some() && has_label;
    let labelled = has_leading || has_trailing;
    let trigger_trailing_icon = tool.trailing_icon.filter(|_| has_trailing);
    // A labelled tool's glyph is an icon tool's, at the medium step, unless
    // set: at the small step its strokes read paler than the label.
    let node_theme = world.node_theme(id);
    let trigger_icon_size = if labelled {
        Some(trigger_icon_size.unwrap_or_else(|| {
            let size = if tool.submenu {
                nana_ui_core::ControlSize::Small
            } else {
                nana_ui_core::ControlSize::Medium
            };
            size.text_size_in(node_theme.typography())
        }))
    } else {
        trigger_icon_size
    };
    let labelled_gap = labelled.then(|| {
        if tool.submenu {
            node_theme.spacing().md
        } else {
            node_theme.spacing().sm
        }
    });
    let has_chrome = open || has_trigger;
    if has_chrome {
        let visual = MenuSurfaceVisual {
            kind,
            open,
            // The label is the accessible name only while content draws it.
            trigger: trigger.clone().filter(|_| trigger_content.is_none()),
            trigger_icon,
            trigger_trailing_icon,
            trigger_image: None,
            gap,
            overlay: has_trigger.then_some(TriggeredMenuOverlay {
                placement,
                alignment,
                width: width.max(MENU_MIN_WIDTH),
                padding,
                gap,
                trigger_content,
                trigger_icon_size: trigger_icon_size
                    .filter(|_| trigger_icon.is_some() || trigger_trailing_icon.is_some()),
                trigger_label_gap: labelled_gap,
                overlay_mount,
                hover_bridge,
                bare_surface,
                viewport_inset,
                fit_content: tool.fit_content,
                submenu: tool.submenu,
            }),
            query: None,
            rows: Arc::from([]),
            highlighted: None,
            scroll: SelectMenuScroll::default(),
        };
        if world.widget_visual_as::<MenuSurfaceVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
    } else if world.widget_visual(id).is_some() {
        mutations.set_widget_visual::<MenuSurfaceVisual>(id, None);
    }
    // The trigger label is measured like any other button label, so the closed
    // surface can size itself to the text instead of a fixed box. Icon
    // triggers keep their label as the accessible name only; the square chrome
    // comes from the style instead of text measurement.
    let trigger_text = if (trigger_icon.is_some() && !labelled) || trigger_content.is_some() {
        ""
    } else {
        trigger.as_deref().unwrap_or("")
    };
    if world.text(id) != Some(trigger_text) {
        mutations.set_text(
            id,
            crate::TextContent {
                value: trigger_text.to_string().into(),
            },
        );
    }
    let style = if tool.submenu {
        crate::menus::submenu_row_style(node_theme.recipes().menu(), open, disabled)
    } else if trigger_content.is_some() {
        trigger_content_style()
    } else {
        triggered_menu_style(
            node_theme,
            trigger_icon.is_some(),
            trigger.as_deref(),
            open,
            width,
            padding,
        )
    };
    let style = if let (Some(gap), Some(glyph)) = (labelled_gap, trigger_icon_size) {
        // The label is measured as text; leading/trailing glyphs and their gaps
        // ride inside the horizontal insets.
        let mut style = if compact_trigger {
            crate::view_components::tool_box(trigger_button_style())
        } else {
            style
        };
        let inset = node_theme.metrics().small_control_padding_x();
        // A submenu's row leaves the check column its sibling items leave.
        let column = if tool.submenu {
            crate::menus::menu_row_check_column(id, world)
        } else {
            0.0
        };
        let layout = Arc::make_mut(&mut style.layout);
        layout.padding_left = Some(LengthSpec::Px(
            inset + column + if has_leading { glyph + gap } else { 0.0 },
        ));
        layout.padding_right = Some(LengthSpec::Px(
            inset + if has_trailing { glyph + gap } else { 0.0 },
        ));
        style.set_control_padding_x(None);
        style
    } else if compact_trigger && trigger_icon.is_some() && trigger_content.is_none() {
        crate::view_components::compact_icon_style(style)
    } else if compact_trigger && trigger_content.is_some() {
        fitted_content_style(style)
    } else {
        style
    };
    let style = if bare_trigger && has_trigger {
        bare_trigger_style(style, open)
    } else {
        style
    };
    let style = match tool.kind.filter(|_| has_trigger) {
        Some(kind) => {
            let variant = node_theme.recipes().button().variant(kind);
            let mut style = style;
            style.set_foreground(Some(variant.foreground));
            style.set_background(if open {
                Some(variant.pressed_background)
            } else {
                variant.background
            });
            style.set_border(variant.border);
            if variant.border.is_none() {
                let layout = Arc::make_mut(&mut style.layout);
                layout.border_width = Some(0.0);
                layout.theme.border_width = None;
            }
            style.interaction.hovered.background = Some(variant.hovered_background);
            style.interaction.pressed.background = Some(variant.pressed_background);
            style
        }
        None => style,
    };
    let style = match trigger_style.filter(|_| has_trigger) {
        Some(over) => style.overlaid(over),
        None => style,
    };
    project_common(
        id,
        world,
        mutations,
        &style,
        InteractionState {
            pointer_events: !disabled && (open || has_trigger),
            focusable: !disabled && has_trigger,
        },
        AccessibilityState {
            role: if tool.submenu {
                AccessibilityRole::MenuItem
            } else {
                AccessibilityRole::Menu
            },
            has_popup: tool.submenu,
            expanded: tool.submenu.then_some(open),
            disabled,
            label: Some(if accessible_name.is_empty() {
                trigger.unwrap_or_else(|| Arc::from(label))
            } else {
                Arc::clone(accessible_name)
            }),
            ..AccessibilityState::default()
        },
    );
}

/// The surface an open triggered menu (Popover, ActionMenu, HoverCard) hangs
/// above the page, in viewport coordinates: its items' box and padding.
/// `None` while closed, and for a menu with no trigger, whose surface is its
/// own in-flow box.
pub fn hanging_surface(world: &UiWorld, id: StableNodeId) -> Option<LayoutBox> {
    let MenuSurfaceVisual {
        open: true,
        overlay: Some(overlay),
        ..
    } = world.widget_visual_as::<MenuSurfaceVisual>(id)?
    else {
        return None;
    };
    let visual = world.widget_visual_as::<MenuSurfaceVisual>(id)?;
    let has_trigger = visual.has_trigger();
    let surface = overlay_surface_from_items(world, id, Some(overlay));
    (has_trigger && surface.width > 0.0 && surface.height > 0.0).then_some(surface)
}

pub fn overlay_surface_from_items(
    world: &UiWorld,
    id: StableNodeId,
    overlay: Option<&TriggeredMenuOverlay>,
) -> LayoutBox {
    let Some(overlay) = overlay else {
        return LayoutBox::default();
    };
    let children = world.node(id).map(|node| node.children).unwrap_or_default();
    let children = children
        .into_iter()
        .filter(|child| overlay.trigger_content != Some(*child));
    let mut min_x = f32::MAX;
    let mut min_y = f32::MAX;
    let mut max_x = f32::MIN;
    let mut max_y = f32::MIN;
    let mut any = false;
    for child in children {
        // A closed branch leaves the items' last boxes behind until layout
        // writes zeros. Those boxes are not on screen; counting them paints
        // the card after it has already closed.
        if !world.is_overlay_reachable(child) {
            continue;
        }
        let Some(child_box) = world.component_layout_box(child) else {
            continue;
        };
        if child_box.width <= 0.0 && child_box.height <= 0.0 {
            continue;
        }
        any = true;
        min_x = min_x.min(child_box.x);
        min_y = min_y.min(child_box.y);
        max_x = max_x.max(child_box.x + child_box.width);
        max_y = max_y.max(child_box.y + child_box.height);
    }
    if !any {
        return LayoutBox::default();
    }
    LayoutBox {
        x: min_x - overlay.padding,
        y: min_y - overlay.padding,
        width: (max_x - min_x) + overlay.padding * 2.0,
        height: (max_y - min_y) + overlay.padding * 2.0,
    }
}

fn triggered_menu_style(
    node_theme: &nana_ui_core::CompiledTheme,
    icon_trigger: bool,
    trigger: Option<&str>,
    open: bool,
    width: f32,
    padding: f32,
) -> NodeStyle {
    if icon_trigger {
        return trigger_icon_button_style();
    }
    if trigger.is_some() {
        return trigger_button_style();
    }
    let menu = node_theme.recipes().menu();
    if !open {
        // Nothing to press and nothing to show, so the node keeps the smallest
        // box that stays out of the way.
        return NodeStyle {
            layout: Arc::new(nana_ui_core::LayoutStyle {
                width: Some(LengthSpec::Px(nana_ui_core::HAIRLINE)),
                height: Some(LengthSpec::Px(nana_ui_core::HAIRLINE)),
                overflow_x: OverflowSpec::Hidden,
                overflow_y: OverflowSpec::Hidden,
                ..nana_ui_core::LayoutStyle::default()
            }),
            ..NodeStyle::default()
        }
        .with_foreground(Some(menu.item_foreground));
    }
    let item_gap = node_theme.spacing().resolve(menu.item_gap);
    let mut theme = nana_ui_core::ThemeLayout::default();
    theme.gap = Some(nana_ui_core::ThemeToken::MenuItemGap.into());
    NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            width: Some(LengthSpec::Px(width.max(MENU_MIN_WIDTH))),
            min_width: Some(LengthSpec::Px(MENU_MIN_WIDTH)),
            direction: Some(FlexDirection::Column),
            gap: Some(LengthSpec::Px(item_gap)),
            theme: theme.into(),
            padding_left: Some(LengthSpec::Px(padding)),
            padding_right: Some(LengthSpec::Px(padding)),
            padding_top: Some(LengthSpec::Px(padding)),
            padding_bottom: Some(LengthSpec::Px(padding)),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..NodeStyle::default()
    }
    .with_foreground(Some(menu.item_foreground))
    .with_radius(Some(menu.surface_radius))
}

/// The trigger carries the same chrome contract as [`ButtonKind::Menu`]
/// (`Button`), so a standalone menu button and an in-place action-menu trigger
/// read as one control; hover and press colours resolve through the usual
/// interaction overlay.
pub fn trigger_button_style() -> NodeStyle {
    let mut style = NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            // Keep the trigger content-sized in a stretching column without
            // overriding the parent's cross-axis alignment in a toolbar row.
            width: Some(LengthSpec::Shrink),
            border_width: Some(nana_ui_core::HAIRLINE),
            theme: nana_ui_core::ThemeLayout {
                border_width: Some(
                    nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into(),
                ),
                ..nana_ui_core::ThemeLayout::default()
            }
            .into(),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..NodeStyle::default()
    }
    .with_background(Some(SemanticColorRole::Subtle))
    .with_border_role(Some(SemanticColorRole::BorderSoft))
    .with_foreground(Some(SemanticColorRole::Text))
    .with_shape(Some(nana_ui_core::ShapeRole::Button))
    .with_control_height(Some(nana_ui_core::ControlHeight::Exact(
        nana_ui_core::ControlSize::Small,
    )))
    .with_control_padding_x(Some(nana_ui_core::ControlPadding::Standard));
    style.interaction.hovered.background = Some(SemanticColorRole::Hover);
    style.interaction.pressed.background = Some(SemanticColorRole::Active);
    style
}

/// A trigger drawn by a child shares the text trigger's chrome and lays the
/// child out inside it, centred on the cross axis.
pub fn trigger_content_style() -> NodeStyle {
    let mut style = trigger_button_style();
    let layout = Arc::make_mut(&mut style.layout);
    layout.direction = Some(FlexDirection::Row);
    layout.align_items = nana_ui_core::AlignSpec::Center;
    style
}

/// A compact content trigger is exactly its content: no inset and no fixed
/// height, so a child that is itself the target (a color well) fills it to
/// the edge. It keeps the control corners, so the wash follows a well
/// drawn with them.
fn fitted_content_style(mut style: NodeStyle) -> NodeStyle {
    style.set_control_height(None);
    style.set_control_padding_x(None);
    style
}

/// Icon triggers share the text trigger's chrome but take a square min box, so
/// the glyph centers geometrically instead of riding text metrics.
pub fn trigger_icon_button_style() -> NodeStyle {
    let mut style = trigger_button_style();
    style.set_square(Some(nana_ui_core::SquareSize::Control(
        nana_ui_core::ControlSize::Small,
    )));
    style
}

/// Resting trigger without a fill or a border. Hover and press keep the wash
/// already on `style`. While open, the same hover wash marks the anchor.
fn bare_trigger_style(mut style: NodeStyle, open: bool) -> NodeStyle {
    style.set_background(if open {
        Some(SemanticColorRole::Hover)
    } else {
        None
    });
    style.set_border(None);
    let layout = Arc::make_mut(&mut style.layout);
    layout.border_width = Some(0.0);
    layout.theme.border_width = None;
    style
}

pub fn menu_surface_style(width: f32, padding: f32) -> NodeStyle {
    menu_surface_style_in(
        width,
        padding,
        nana_ui_core::builtin_theme(nana_ui_core::ThemeAppearance::Dark),
    )
}

pub fn menu_surface_style_in(
    width: f32,
    padding: f32,
    compiled: &nana_ui_core::CompiledTheme,
) -> NodeStyle {
    let menu = compiled.recipes().menu();
    let mut theme = nana_ui_core::ThemeLayout::default();
    theme.gap = Some(nana_ui_core::ThemeToken::MenuItemGap.into());
    theme.padding_left = Some(nana_ui_core::ThemeToken::MenuSurfacePadding.into());
    theme.padding_right = Some(nana_ui_core::ThemeToken::MenuSurfacePadding.into());
    theme.padding_top = Some(nana_ui_core::ThemeToken::MenuSurfacePadding.into());
    theme.padding_bottom = Some(nana_ui_core::ThemeToken::MenuSurfacePadding.into());
    theme.border_width =
        Some(nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into());
    theme.font_size = Some(nana_ui_core::ThemeToken::Type(nana_ui_core::TypeRole::Body).into());
    NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            position: PositionSpec::Fixed,
            width: Some(LengthSpec::Px(width)),
            min_width: Some(LengthSpec::Px(MENU_MIN_WIDTH)),
            direction: Some(FlexDirection::Column),
            gap: Some(LengthSpec::Px(compiled.spacing().resolve(menu.item_gap))),
            theme: theme.into(),
            padding_left: Some(LengthSpec::Px(padding)),
            padding_right: Some(LengthSpec::Px(padding)),
            padding_top: Some(LengthSpec::Px(padding)),
            padding_bottom: Some(LengthSpec::Px(padding)),
            border_width: Some(nana_ui_core::HAIRLINE),
            z_index: Some(MENU_OVERLAY_Z_INDEX),
            ..nana_ui_core::LayoutStyle::default()
        }),
        ..NodeStyle::default()
    }
    .with_background(Some(menu.surface_background))
    .with_border_role(Some(menu.surface_border))
    .with_foreground(Some(menu.item_foreground))
    .with_radius(Some(menu.surface_radius))
}

pub fn apply_menu_surface_recipe(style: &mut NodeStyle, theme: &nana_ui_core::CompiledTheme) {
    let menu = theme.recipes().menu();
    style.set_background(Some(menu.surface_background));
    style.set_border(Some(menu.surface_border));
    style.set_foreground(Some(menu.item_foreground));
    style.set_radius(Some(menu.surface_radius));
    let pad = theme.spacing().resolve(menu.surface_padding);
    let layout = Arc::make_mut(&mut style.layout);
    layout.gap = Some(LengthSpec::Px(theme.spacing().resolve(menu.item_gap)));
    layout.padding_left = Some(LengthSpec::Px(pad));
    layout.padding_right = Some(LengthSpec::Px(pad));
    layout.padding_top = Some(LengthSpec::Px(pad));
    layout.padding_bottom = Some(LengthSpec::Px(pad));
}

pub fn project_anchored_menu(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    kind: MenuSurfaceKind,
    style: &NodeStyle,
    open: bool,
    overlay_mount: nana_ui_core::OverlayMount,
    label: &str,
) {
    let open = world.project_menu_presence(id, open, mutations);
    if world.overlay_mount(id) != Some(overlay_mount) {
        mutations.set_overlay_mount(id, Some(overlay_mount));
    }
    if open {
        let visual = MenuSurfaceVisual {
            kind,
            open,
            trigger: None,
            trigger_icon: None,
            trigger_trailing_icon: None,
            trigger_image: None,
            gap: 0.0,
            overlay: None,
            query: None,
            rows: Arc::from([]),
            highlighted: None,
            scroll: SelectMenuScroll::default(),
        };
        if world.widget_visual_as::<MenuSurfaceVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
    } else if world.widget_visual(id).is_some() {
        mutations.set_widget_visual::<MenuSurfaceVisual>(id, None);
    }
    let mut style = style.clone();
    apply_menu_surface_recipe(&mut style, world.node_theme(id));
    Arc::make_mut(&mut style.layout).hidden = !open;
    project_common(
        id,
        world,
        mutations,
        &style,
        InteractionState {
            pointer_events: open,
            focusable: false,
        },
        AccessibilityState {
            role: AccessibilityRole::Menu,
            label: Some(Arc::from(label)),
            ..AccessibilityState::default()
        },
    );
}

/// Visual contract attached to triggered menus, action menus, hover cards,
/// and pointer-anchored context menus.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuSurfaceVisual {
    pub kind: MenuSurfaceKind,
    pub open: bool,
    pub trigger: Option<Arc<str>>,
    /// Leading glyph before the trigger label (centered when unlabelled).
    pub trigger_icon: Option<Icon>,
    /// Trailing glyph after [`Self::trigger`] on a labelled trigger (for example `Icons::ChevronDown`).
    pub trigger_trailing_icon: Option<Icon>,
    /// Host-texture trigger (hover-card avatar). Painted by the node's own
    /// custom render slot; the label never becomes a text region.
    pub trigger_image: Option<Arc<str>>,
    pub gap: f32,
    /// Present when this node is an in-flow trigger; the menu items layout
    /// as a separate overlay column and must not share this node's box.
    pub overlay: Option<TriggeredMenuOverlay>,
    pub query: Option<Arc<str>>,
    pub rows: Arc<[SelectOptionData]>,
    pub highlighted: Option<usize>,
    pub scroll: SelectMenuScroll,
}

/// Projected geometry for a [`MenuSurfaceVisual`].
#[derive(Debug, Clone, PartialEq)]
pub struct MenuSurfaceGeometry {
    pub trigger: Option<ComponentTextRegion>,
    pub trigger_icon: Option<(Icon, LayoutBox)>,
    pub trigger_trailing_icon: Option<(Icon, LayoutBox)>,
    /// Image trigger (hover-card avatar): the chrome is circular and the
    /// texture rides the node's own custom render slot.
    pub trigger_image: Option<Arc<str>>,
    pub trigger_surface: Option<ComponentTriggerSurface>,
    pub surface: LayoutBox,
    pub viewport: LayoutBox,
    pub search: Option<ComponentTextRegion>,
    pub search_field: Option<LayoutBox>,
    pub options: Vec<SelectOptionGeometry>,
    pub scroll: f32,
    pub max_scroll: f32,
    pub scrollbar: Option<crate::ScrollbarBar>,
    pub elevation: ComponentElevation,
    pub background: [f32; 4],
    pub border: [f32; 4],
}

impl MenuSurfaceGeometry {
    /// Indexed access to projected context-menu rows.
    pub fn option(&self, index: usize) -> Option<&SelectOptionGeometry> {
        self.options.get(index)
    }
}

impl MenuSurfaceVisual {
    pub(crate) fn has_trigger(&self) -> bool {
        self.trigger.is_some()
            || self.trigger_icon.is_some()
            || self.trigger_trailing_icon.is_some()
            || self.trigger_image.is_some()
            || self.overlay.is_some_and(|o| o.trigger_content.is_some())
    }

    pub(crate) fn geometry_for(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        style: &ComputedStyle,
        style_model: StyleModelRef,
        theme: &nana_ui_core::CompiledTheme,
    ) -> MenuSurfaceGeometry {
        if self.kind == MenuSurfaceKind::ContextMenu
            && (self.query.is_some() || !self.rows.is_empty())
        {
            return crate::menus::context_menu_geometry_in(
                bounds,
                self.query.as_ref(),
                &self.rows,
                self.highlighted,
                self.scroll,
                style_model,
                &world.framework_strings().menu_search,
                world.chrome_text_measure(id),
                theme,
            );
        }
        let trigger_content = self.overlay.and_then(|overlay| overlay.trigger_content);
        let has_trigger = self.has_trigger();
        let surface = if has_trigger {
            if self.open {
                overlay_surface_from_items(world, id, self.overlay.as_ref())
            } else {
                LayoutBox::default()
            }
        } else {
            bounds
        };
        menu_surface_geometry(
            bounds,
            self.trigger.as_ref(),
            self.trigger_icon,
            self.trigger_trailing_icon,
            self.trigger_image.as_ref(),
            trigger_content.is_some(),
            self.overlay
                .is_some_and(|overlay| overlay.trigger_label_gap.is_some()),
            style,
            style_model,
            theme,
            surface,
            &world.component_content_parts(id),
        )
    }
}

impl WidgetVisual for MenuSurfaceVisual {
    fn replaced_by(
        &self,
        world: &mut crate::UiWorld,
        id: crate::StableNodeId,
        next: Option<&crate::WidgetVisualHandle>,
    ) -> crate::VisualReplace {
        let _ = (world, id);
        let next = next.and_then(|next| next.downcast_ref::<Self>());
        let open_state = next.is_none_or(|next| self.open != next.open);
        let rows_changed = next.is_none_or(|next| {
            self.rows != next.rows
                || self.highlighted != next.highlighted
                || self.query != next.query
        });
        crate::VisualReplace {
            // Opening or closing re-projects the whole subtree already.
            accessibility_subtree: rows_changed && !open_state,
            open_state,
            overlay_mount: next.is_some_and(|next| {
                self.open
                    && next.open
                    && self
                        .overlay
                        .zip(next.overlay)
                        .is_some_and(|(a, b)| a.overlay_mount != b.overlay_mount)
            }),
            ..crate::VisualReplace::NONE
        }
    }

    fn introduced(
        &self,
        world: &mut crate::UiWorld,
        id: crate::StableNodeId,
    ) -> crate::VisualReplace {
        let _ = (world, id);
        crate::VisualReplace {
            open_state: true,
            ..crate::VisualReplace::NONE
        }
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>() == Some(self)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_MENU)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SHAPE)
    }

    fn role(&self) -> crate::VisualRole {
        use crate::VisualRole;
        VisualRole::MENU_SURFACE
            .union(VisualRole::READS_PAGE.when(self.open))
            .union(
                VisualRole::VIRTUAL_NODES
                    .when(self.open && self.kind == MenuSurfaceKind::ContextMenu),
            )
            .union(VisualRole::HOVER_SURFACE.when(self.kind == MenuSurfaceKind::HoverCard))
            .union(VisualRole::HOVER_TRACKED_SURFACE.when(
                self.kind == MenuSurfaceKind::HoverCard
                    || (self.kind == MenuSurfaceKind::Popover
                        && self.overlay.is_some_and(|o| o.hover_bridge)),
            ))
            .union(VisualRole::OPEN_SURFACE.when(self.open))
    }

    fn extend_virtual_accessibility_children(
        &self,
        id: StableNodeId,
        children: &mut Vec<StableNodeId>,
    ) {
        if self.kind == MenuSurfaceKind::ContextMenu && self.open {
            children.extend(
                crate::menu_row_slots(&self.rows)
                    .into_iter()
                    .filter_map(|slot| crate::virtual_menu_item_id(id, slot)),
            );
        }
    }

    fn project_virtual_accessibility(
        &self,
        world: &UiWorld,
        node: &mut crate::AccessibilityNode,
        pages: &mut Vec<LayoutBox>,
        to_viewport: &mut dyn FnMut(LayoutBox) -> Option<LayoutBox>,
    ) -> Vec<crate::AccessibilityNode> {
        if self.kind != MenuSurfaceKind::ContextMenu || !self.open {
            return Vec::new();
        }
        let rows = &self.rows;
        let highlighted = self.highlighted;
        let geometry = world.menu_surface_geometry(node.id);
        let options = geometry.as_ref().map_or(&[][..], |g| g.options.as_slice());
        let viewport = geometry
            .as_ref()
            .filter(|g| g.max_scroll > 0.0 && g.viewport.height > 0.0)
            .map(|g| g.viewport);
        let count = rows.len().max(1) as f32;
        let slots = crate::menu_row_slots(rows);
        let surface = world.component_layout_box(node.id).unwrap_or(node.bounds);
        rows.iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let id = crate::virtual_menu_item_id(node.id, slots[index])?;
                let page = options
                    .get(index)
                    .map(|option| option.bounds)
                    .unwrap_or_else(|| LayoutBox {
                        x: surface.x,
                        y: surface.y + surface.height * index as f32 / count,
                        width: surface.width,
                        height: surface.height / count,
                    });
                let page = match viewport {
                    Some(viewport) => crate::world::intersect_layout_boxes(page, viewport)?,
                    None => page,
                };
                let bounds = to_viewport(page).unwrap_or(page);
                pages.push(page);
                Some(crate::AccessibilityNode {
                    id,
                    parent: Some(node.id),
                    children: Vec::new(),
                    role: row.mark.role(),
                    secure: false,
                    label: Some(
                        row.accessible_name
                            .clone()
                            .filter(|name| !name.is_empty())
                            .unwrap_or_else(|| Arc::clone(&row.label)),
                    ),
                    value: None,
                    description: row.hint.clone(),
                    role_description: None,
                    disabled: row.disabled,
                    display_only: false,
                    inert: node.inert,
                    checked: row.mark.checked(),
                    mixed: false,
                    orientation: None,
                    selected: row.mark.selected(),
                    level: None,
                    expanded: None,
                    active_descendant: None,
                    position_in_set: None,
                    set_size: None,
                    multiselectable: false,
                    has_popup: false,
                    multiline: false,
                    editable: false,
                    selection: None,
                    modal: false,
                    busy: false,
                    invalid: false,
                    live: None,
                    numeric_minimum: None,
                    numeric_maximum: None,
                    numeric_step: None,
                    numeric_value: None,
                    scroll_x: None,
                    scroll_y: None,
                    focused: highlighted == Some(index),
                    bounds,
                    transform: None,
                    scroll: [0.0, 0.0],
                    clip: node.clip,
                    writing: node.writing,
                })
            })
            .collect()
    }

    fn virtual_menu_row_index(&self, slot: u16) -> Option<usize> {
        crate::menu_row_index(&self.rows, slot)
    }

    fn triggered_menu_overlay(&self, require_trigger: bool) -> Option<TriggeredMenuOverlay> {
        if !self.open {
            return None;
        }
        if require_trigger && !self.has_trigger() {
            return None;
        }
        self.overlay
    }

    fn is_open_action_menu(&self) -> bool {
        self.open && self.kind == MenuSurfaceKind::ActionMenu
    }

    fn closed_hides(&self, child: StableNodeId) -> bool {
        !self.open && self.overlay.and_then(|overlay| overlay.trigger_content) != Some(child)
    }

    fn has_triggered_overlay_chrome(&self) -> bool {
        self.overlay.is_some() && self.has_trigger()
    }

    fn keeps_trigger_unblocked(&self, child: Option<StableNodeId>) -> bool {
        self.has_trigger()
            && (child.is_none() || self.overlay.and_then(|o| o.trigger_content) == child)
    }

    fn overlay_connector_box(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        child: Option<StableNodeId>,
    ) -> Option<LayoutBox> {
        if !self.open || world.surface_closing(id) {
            return None;
        }
        let overlay = self.overlay?;
        if self.kind != MenuSurfaceKind::HoverCard && !overlay.hover_bridge {
            return None;
        }
        match child {
            None => {
                if world
                    .first_hittable_overlay_descendant(id, overlay.trigger_content)
                    .is_some()
                {
                    return None;
                }
            }
            Some(child_id) => {
                if Some(child_id) == overlay.trigger_content {
                    return None;
                }
                if world.first_hittable_overlay_descendant(id, overlay.trigger_content)
                    != Some(child_id)
                {
                    return None;
                }
            }
        }
        let trigger = world.component_layout_box(id)?;
        let trigger_bounds = world.project_input_bounds(id, trigger).unwrap_or(trigger);
        let surface_bounds = overlay_surface_from_items(world, id, Some(&overlay));
        crate::world::overlay_connector_box(trigger_bounds, surface_bounds)
    }

    fn overlay_mount(&self) -> Option<nana_ui_core::OverlayMount> {
        self.overlay.map(|overlay| overlay.overlay_mount)
    }

    fn paint_depends_on_child(&self, child: StableNodeId) -> bool {
        self.open
            && self
                .overlay
                .is_some_and(|overlay| overlay.trigger_content != Some(child))
    }

    fn presentation_pivot(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
    ) -> Option<[f32; 2]> {
        if !self.open || !self.has_trigger() {
            return None;
        }
        let surface = overlay_surface_from_items(world, id, self.overlay.as_ref());
        let x = (bounds.x + bounds.width / 2.0)
            .min(surface.x + surface.width)
            .max(surface.x);
        let y = (bounds.y + bounds.height / 2.0)
            .min(surface.y + surface.height)
            .max(surface.y);
        Some([x - bounds.x, y - bounds.y])
    }

    fn invalidates_node_text_constraint(&self) -> bool {
        true
    }

    fn content_layout_changed(&self, prev: Option<&dyn std::any::Any>) -> bool {
        prev.and_then(|prev| prev.downcast_ref::<Self>())
            .is_some_and(|old| {
                old.overlay.and_then(|overlay| overlay.trigger_icon_size)
                    != self.overlay.and_then(|overlay| overlay.trigger_icon_size)
            })
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        _content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        use crate::layout_engine::parts::{NO_CONTENT_PARTS, content_parts};
        if let Some(gap) = self.overlay.and_then(|overlay| overlay.trigger_label_gap)
            && self.trigger.as_ref().is_some_and(|label| !label.is_empty())
            && (self.trigger_icon.is_some() || self.trigger_trailing_icon.is_some())
        {
            let padding = world.used_layout_padding(id);
            let extent = self
                .overlay
                .and_then(|overlay| overlay.trigger_icon_size)
                .unwrap_or(TRIGGER_ICON_SIZE)
                .min(bounds.height);
            let lane = bounds.x + padding.left;
            let text_w = (bounds.width - padding.left - padding.right).max(0.0);
            return Some(content_parts([
                self.trigger_icon.map(|_| {
                    crate::LayoutPart::new(
                        crate::LayoutPartKind::LeadingContent,
                        LayoutBox {
                            x: lane - gap - extent,
                            y: bounds.y + (bounds.height - extent) / 2.0,
                            width: extent,
                            height: extent,
                        },
                    )
                }),
                Some(crate::LayoutPart::new(
                    crate::LayoutPartKind::TextContent,
                    LayoutBox {
                        x: lane,
                        width: text_w,
                        ..bounds
                    },
                )),
                self.trigger_trailing_icon.map(|_| {
                    crate::LayoutPart::new(
                        crate::LayoutPartKind::TrailingContent,
                        LayoutBox {
                            x: lane + text_w + gap,
                            y: bounds.y + (bounds.height - extent) / 2.0,
                            width: extent,
                            height: extent,
                        },
                    )
                }),
            ]));
        }
        if self.trigger_icon.is_some() {
            let extent = self
                .overlay
                .and_then(|overlay| overlay.trigger_icon_size)
                .unwrap_or(TRIGGER_ICON_SIZE)
                .min(bounds.width)
                .min(bounds.height);
            return Some(content_parts([Some(crate::LayoutPart::new(
                crate::LayoutPartKind::LeadingContent,
                LayoutBox {
                    x: bounds.x + (bounds.width - extent) / 2.0,
                    y: bounds.y + (bounds.height - extent) / 2.0,
                    width: extent,
                    height: extent,
                },
            ))]));
        }
        if self.trigger_image.is_none()
            && self.trigger.as_ref().is_some_and(|label| !label.is_empty())
        {
            let padding = world.used_layout_padding(id);
            return Some(content_parts([Some(crate::LayoutPart::new(
                crate::LayoutPartKind::TextContent,
                LayoutBox {
                    x: bounds.x + padding.left,
                    width: (bounds.width - padding.left - padding.right).max(0.0),
                    ..bounds
                },
            ))]));
        }
        Some(NO_CONTENT_PARTS)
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
                .component_content_box(id)
                .and_then(|_| {
                    crate::layout_engine::parts::part_bounds(
                        &world.component_content_parts(id),
                        crate::LayoutPartKind::TextContent,
                    )
                })
                .map_or(available_width, |part| part.width.max(0.0)),
        )
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let geometry = self.geometry_for(
            ctx.id,
            ctx.world,
            ctx.bounds,
            ctx.style,
            ctx.style_model,
            ctx.theme,
        );
        let mut out = self.paint_with_geometry(
            &geometry,
            ctx.source_style.layout.as_ref(),
            ctx.style,
            ctx.style_model,
            ctx.theme,
            ctx.chrome_radii,
        );
        // Keep identifying triggered menus once closed so the trigger (and any
        // `trigger_content` subtree) stays outside the `FillMode::Forwards`
        // closing fade/scale retained on the menu node (mirroring
        // `UiWorld::has_triggered_menu_chrome`).
        if let Some(overlay) = self.overlay.filter(|_| self.has_trigger()) {
            out.floating_overlay = Some(WidgetFloatingOverlay {
                kind: WidgetFloatingOverlayKind::TriggeredSurface,
                overlay_mount: overlay.overlay_mount,
                trigger_content: overlay.trigger_content,
            });
            out.presentation_pivot = self.presentation_pivot(ctx.id, ctx.world, ctx.bounds);
        }
        out
    }
}

impl MenuSurfaceVisual {
    pub fn paint_with_geometry(
        &self,
        geometry: &MenuSurfaceGeometry,
        layout: &nana_ui_core::LayoutStyle,
        style: &crate::ComputedStyle,
        style_model: StyleModelRef,
        theme: &nana_ui_core::CompiledTheme,
        chrome_radii: nana_ui_core::ChromeRadii,
    ) -> WidgetPaintOutput {
        let mut out = WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::None,
            ..WidgetPaintOutput::default()
        };
        if let Some(chrome) = geometry.trigger_surface
            && (chrome.background.is_some() || chrome.border.is_some())
        {
            let corner_radius = if geometry.trigger_image.is_some() {
                [chrome.bounds.width.min(chrome.bounds.height) * 0.5; 4]
            } else if layout.border_radius.is_some() || layout.paint.border_radii.is_some() {
                let mut radii =
                    layout.resolved_border_radii(chrome.bounds.width, chrome.bounds.height);
                if let Some(nana_ui_core::ClipPath::Inset(inset)) = layout.paint.clip_path.as_ref()
                {
                    let round = inset.resolve_round(chrome.bounds.width, chrome.bounds.height);
                    if round > 0.0 {
                        radii = radii.map(|radius| radius.max(round));
                    }
                }
                radii
            } else if self.overlay.is_some_and(|overlay| overlay.submenu) {
                [chrome_radii.menu_row; 4]
            } else {
                [chrome_radii.sm; 4]
            };
            out.push(
                1,
                WidgetPaintOp::Quad(WidgetQuad {
                    rect: chrome.bounds,
                    fill: chrome.background.map(Into::into),
                    border: chrome.border.map(|border| (border.into(), 1.0)),
                    corner_radius,
                    ..WidgetQuad::default()
                }),
            );
        }
        if let Some((icon, icon_bounds)) = geometry.trigger_icon {
            let color = if let Some(ref label) = geometry.trigger {
                label.color.or_else(|| style.text_paint())
            } else {
                Some(
                    style_model
                        .color(theme.recipes().menu().item_foreground)
                        .as_rgba_array()
                        .into(),
                )
            };
            out.push(
                2,
                WidgetPaintOp::Icon(WidgetIcon {
                    bounds: icon_bounds,
                    glyph: WidgetGlyph::Icon(icon),
                    color,
                    align_to_adjacent_text: false,
                }),
            );
        }
        if let Some(ref trigger) = geometry.trigger {
            out.push(
                if geometry.trigger_icon.is_some() {
                    3
                } else {
                    2
                },
                WidgetPaintOp::Text(WidgetText {
                    bounds: trigger.bounds,
                    content: trigger.content.clone(),
                    color: trigger.color,
                    font_size: trigger.font_size,
                    font_weight: trigger.font_weight,
                    horizontal_alignment: TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: geometry.trigger_trailing_icon.is_some(),
                    ..WidgetText::default()
                }),
            );
        }
        if let Some((icon, icon_bounds)) = geometry.trigger_trailing_icon {
            let color = if let Some(ref label) = geometry.trigger {
                label.color.or_else(|| style.text_paint())
            } else {
                Some(
                    style_model
                        .color(SemanticColorRole::Muted)
                        .as_rgba_array()
                        .into(),
                )
            };
            out.push(
                4,
                WidgetPaintOp::Icon(WidgetIcon {
                    bounds: icon_bounds,
                    glyph: WidgetGlyph::Icon(icon),
                    color,
                    align_to_adjacent_text: true,
                }),
            );
        }
        let surface_radius = theme
            .recipes()
            .menu()
            .surface_radius
            .resolve(style_model.metrics);
        let paint_outer_surface = !self.overlay.is_some_and(|overlay| overlay.bare_surface);
        if paint_outer_surface && geometry.surface.height > 1.0 && geometry.surface.width > 1.0 {
            let quad = WidgetQuad {
                rect: geometry.surface,
                fill: Some(geometry.background.into()),
                border: Some((geometry.border.into(), 1.0)),
                corner_radius: [surface_radius; 4],
                elevation: Some(geometry.elevation),
                use_parent_clips: geometry.trigger_surface.is_none(),
                ..WidgetQuad::default()
            };
            if geometry.trigger_surface.is_some() {
                out.push_tagged(
                    WidgetTaggedOp::new(TRIGGERED_OVERLAY_SURFACE_SLOT, WidgetPaintOp::Quad(quad))
                        .with_floating_overlay(),
                );
            } else {
                out.push(0, WidgetPaintOp::Quad(quad));
            }
        }
        if let Some(field) = geometry.search_field {
            out.push(
                3,
                WidgetPaintOp::Quad(WidgetQuad {
                    rect: field,
                    fill: Some(geometry.background.into()),
                    border: Some((geometry.border.into(), 1.0)),
                    corner_radius: [chrome_radii.field; 4],
                    ..WidgetQuad::default()
                }),
            );
        }
        if let Some(ref search) = geometry.search {
            out.push(
                4,
                WidgetPaintOp::Text(WidgetText {
                    bounds: search.bounds,
                    content: search.content.clone(),
                    color: search.color,
                    font_size: search.font_size,
                    font_weight: search.font_weight,
                    horizontal_alignment: TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    ..WidgetText::default()
                }),
            );
        }
        let clip_rows = geometry.max_scroll > 0.0 && geometry.viewport.height > 0.0;
        let menu_pad = theme
            .spacing()
            .resolve(theme.recipes().menu().surface_padding);
        let clip_radius = (surface_radius - menu_pad).max(0.0);
        let clip_op = |op: WidgetTaggedOp| {
            if clip_rows {
                op.with_rounded_extra_clip(geometry.viewport, clip_radius)
            } else {
                op
            }
        };
        for (index, option) in geometry.options.iter().enumerate() {
            if clip_rows
                && (option.bounds.y >= geometry.viewport.y + geometry.viewport.height
                    || option.bounds.y + option.bounds.height <= geometry.viewport.y)
            {
                continue;
            }
            if let Some(background) = option.background {
                out.push_tagged(clip_op(WidgetTaggedOp::new(
                    widget_collection_slot(CONTEXT_MENU_BACKGROUNDS, index),
                    WidgetPaintOp::Quad(WidgetQuad {
                        rect: option.bounds,
                        fill: Some(background.into()),
                        corner_radius: [chrome_radii.menu_row; 4],
                        ..WidgetQuad::default()
                    }),
                )));
            }
            if let Some(ref image) = option.image {
                push_component_image(
                    &mut out,
                    widget_collection_slot(CONTEXT_MENU_IMAGE_BACKDROPS, index),
                    widget_collection_slot(CONTEXT_MENU_IMAGES, index),
                    image,
                    clip_op,
                );
            }
            if let Some((icon, icon_bounds, color)) = option.icon {
                out.push_tagged(clip_op(WidgetTaggedOp::new(
                    widget_collection_slot(CONTEXT_MENU_ICONS, index),
                    WidgetPaintOp::Icon(WidgetIcon {
                        bounds: icon_bounds,
                        glyph: WidgetGlyph::Icon(icon),
                        color: Some(color.into()),
                        align_to_adjacent_text: false,
                    }),
                )));
            }
            out.push_tagged(clip_op(WidgetTaggedOp::new(
                widget_collection_slot(CONTEXT_MENU_LABELS, index),
                WidgetPaintOp::Text(WidgetText {
                    bounds: option.label.bounds,
                    content: option.label.content.clone(),
                    color: option.label.color,
                    font_size: option.label.font_size,
                    font_weight: option.label.font_weight,
                    horizontal_alignment: TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    rich_text: option
                        .rich_content
                        .as_ref()
                        .and_then(|c| c.rich_text().cloned()),
                    ..WidgetText::default()
                }),
            )));
            if let Some(ref hint) = option.hint {
                out.push_tagged(clip_op(WidgetTaggedOp::new(
                    widget_collection_slot(CONTEXT_MENU_HINTS, index),
                    WidgetPaintOp::Text(WidgetText {
                        bounds: hint.bounds,
                        content: hint.content.clone(),
                        color: hint.color,
                        font_size: hint.font_size,
                        font_weight: hint.font_weight,
                        horizontal_alignment: TextHorizontalAlignment::End,
                        vertical_alignment: TextVerticalAlignment::Center,
                        ellipsis: true,
                        ..WidgetText::default()
                    }),
                )));
            }
        }
        if let Some(bar) = geometry.scrollbar.as_ref() {
            crate::select::push_menu_scrollbar_ops(&mut out, CONTEXT_MENU_SCROLLBAR, bar, |op| op);
        }
        out
    }
}

/// A triggered menu's paint over its published trigger parts: the label in
/// its `TextContent` lane, the glyph in its `LeadingContent` square
/// (`UiWorld::solve_content_parts_at`). Neither is placed here.
#[allow(clippy::too_many_arguments)]
pub fn menu_surface_geometry(
    bounds: LayoutBox,
    trigger: Option<&Arc<str>>,
    trigger_icon: Option<Icon>,
    trigger_trailing_icon: Option<Icon>,
    trigger_image: Option<&Arc<str>>,
    trigger_content: bool,
    trigger_labelled: bool,
    style: &crate::ComputedStyle,
    style_model: StyleModelRef,
    theme: &nana_ui_core::CompiledTheme,
    surface: LayoutBox,
    parts: &crate::layout_engine::parts::ContentParts,
) -> MenuSurfaceGeometry {
    use crate::LayoutPartKind;
    use crate::layout_engine::parts::part_bounds;
    let palette = &style_model.palette;
    let menu = theme.recipes().menu();
    let has_trigger = trigger.is_some()
        || trigger_icon.is_some()
        || trigger_trailing_icon.is_some()
        || trigger_image.is_some()
        || trigger_content;
    let trigger_h = if has_trigger { bounds.height } else { 0.0 };
    // In icon and image modes the trigger text is only the accessible name, so
    // no text region is emitted and the chrome owns the visuals.
    let label = if (trigger_icon.is_none() || trigger_labelled) && trigger_image.is_none() {
        trigger.filter(|value| !value.is_empty())
    } else {
        None
    };
    let trigger_bounds = LayoutBox {
        x: bounds.x,
        y: bounds.y,
        width: bounds.width,
        height: trigger_h,
    };
    MenuSurfaceGeometry {
        trigger: label
            .zip(part_bounds(parts, LayoutPartKind::TextContent))
            .map(|(value, bounds)| ComponentTextRegion {
                bounds,
                content: Arc::clone(value).into(),
                color: Some(
                    style
                        .color_in_authored_space()
                        .unwrap_or_else(|| palette.text.as_rgba_array().into()),
                ),
                font_size: style.font_size,
                font_weight: None,
            }),
        trigger_icon: trigger_icon.zip(part_bounds(parts, LayoutPartKind::LeadingContent)),
        trigger_trailing_icon: trigger_trailing_icon
            .zip(part_bounds(parts, LayoutPartKind::TrailingContent)),
        trigger_image: trigger_image.cloned(),
        // Hover and press already resolved into the computed style, so the
        // trigger reads its chrome from there rather than the raw palette.
        trigger_surface: has_trigger.then_some(crate::ComponentTriggerSurface {
            bounds: trigger_bounds,
            background: style.background,
            border: style.border_color,
        }),
        surface,
        viewport: LayoutBox::default(),
        search: None,
        search_field: None,
        options: Vec::new(),
        scroll: 0.0,
        max_scroll: 0.0,
        scrollbar: None,
        elevation: ComponentElevation::from_shadow(theme.effects().shadow(menu.surface_elevation)),
        background: style_model.color(menu.surface_background).as_rgba_array(),
        border: style_model.color(menu.surface_border).as_rgba_array(),
    }
}

/// What an anchored surface does when neither side of its anchor holds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorOverflow {
    /// Keep its size and its side, and move into the room: it overlaps the
    /// anchor rather than leave the room (a menu, a popover).
    Shift,
    /// Take the roomier side and shrink to it, and shrink across to the
    /// room's width or height (a drop-down list, which scrolls).
    Cap,
}

/// The one placement every anchored surface uses: popovers, triggered and
/// pointer menus (through [`nana_ui_core::AnchorSpec`] in layout), and the
/// select drop-down.
///
/// The surface of `width` × `height` hangs from `anchor` on `placement`'s
/// side, `gap` away, with `alignment` along that side. It takes that side
/// if it fits there. Otherwise it flips to the opposite side if it fits
/// there. Otherwise `overflow` decides. Across the side it is then kept
/// inside `room`. A zero-sized `anchor` is a point.
#[allow(clippy::too_many_arguments)]
pub fn resolve_anchored_surface(
    anchor: LayoutBox,
    width: f32,
    height: f32,
    room: LayoutBox,
    placement: PopoverPlacement,
    alignment: PopoverAlignment,
    gap: f32,
    overflow: AnchorOverflow,
) -> LayoutBox {
    let vertical = matches!(placement, PopoverPlacement::Top | PopoverPlacement::Bottom);
    // Along the side's axis: the anchor's span, the room's, the surface's
    // extent, and whether the preferred side is after the anchor.
    let (anchor_start, anchor_end, room_start, room_end, extent) = if vertical {
        (
            anchor.y,
            anchor.y + anchor.height,
            room.y,
            room.y + room.height,
            height,
        )
    } else {
        (
            anchor.x,
            anchor.x + anchor.width,
            room.x,
            room.x + room.width,
            width,
        )
    };
    let prefers_after = matches!(
        placement,
        PopoverPlacement::Bottom | PopoverPlacement::Right
    );
    let space_after = (room_end - (anchor_end + gap)).max(0.0);
    let space_before = ((anchor_start - gap) - room_start).max(0.0);
    let (preferred, other) = if prefers_after {
        (space_after, space_before)
    } else {
        (space_before, space_after)
    };
    let (after, extent) = if extent <= preferred {
        (prefers_after, extent)
    } else if extent <= other {
        (!prefers_after, extent)
    } else {
        match overflow {
            AnchorOverflow::Shift => (prefers_after, extent),
            AnchorOverflow::Cap if space_after >= space_before => (true, space_after),
            AnchorOverflow::Cap => (false, space_before),
        }
    };
    let extent = match overflow {
        AnchorOverflow::Shift => extent,
        AnchorOverflow::Cap => extent.min((room_end - room_start).max(0.0)),
    };
    let mut main = if after {
        anchor_end + gap
    } else {
        anchor_start - gap - extent
    };
    // An anchor inside the room already leaves a capped surface inside it; one
    // scrolled out of the room would take the surface along.
    main = main.clamp(room_start, (room_end - extent).max(room_start));
    // Across the side: aligned to the anchor, then kept in the room.
    let (cross_anchor, cross_anchor_extent, cross_room, cross_room_extent, mut cross_extent) =
        if vertical {
            (anchor.x, anchor.width, room.x, room.width, width)
        } else {
            (anchor.y, anchor.height, room.y, room.height, height)
        };
    if overflow == AnchorOverflow::Cap {
        cross_extent = cross_extent.min(cross_room_extent.max(0.0));
    }
    let cross = match alignment {
        PopoverAlignment::Start => cross_anchor,
        PopoverAlignment::Center => cross_anchor + cross_anchor_extent / 2.0 - cross_extent / 2.0,
        PopoverAlignment::End => cross_anchor + cross_anchor_extent - cross_extent,
    }
    .clamp(
        cross_room,
        (cross_room + cross_room_extent - cross_extent).max(cross_room),
    );
    if vertical {
        LayoutBox {
            x: cross,
            y: main,
            width: cross_extent,
            height: extent,
        }
    } else {
        LayoutBox {
            x: main,
            y: cross,
            width: extent,
            height: cross_extent,
        }
    }
}

/// Where an anchored surface of `surface_width` × `surface_height` opens
/// against `trigger` inside `viewport`: [`resolve_anchored_surface`] with
/// [`AnchorOverflow::Shift`]. The surface flips to the opposite side when
/// only that side has room for it, as a tooltip does, and is kept inside the
/// viewport. A surface with room on neither side overlaps its trigger rather
/// than leave the window.
pub fn resolve_popover_origin(
    trigger: LayoutBox,
    surface_width: f32,
    surface_height: f32,
    viewport: LayoutBox,
    placement: PopoverPlacement,
    alignment: PopoverAlignment,
    gap: f32,
) -> (f32, f32) {
    let surface = resolve_anchored_surface(
        trigger,
        surface_width,
        surface_height,
        viewport,
        placement,
        alignment,
        gap,
        AnchorOverflow::Shift,
    );
    (surface.x, surface.y)
}

/// Where a surface that hangs off a point by its corner opens: `gap` away
/// on `horizontal`'s side and on `vertical`'s side, each flipped on its own
/// when only the other side has room, then kept inside `room`. A chart's
/// tooltip stands beside and above the pointer this way.
///
/// Each axis is [`resolve_anchored_surface`] with the point as its anchor.
pub fn resolve_corner_surface(
    point: (f32, f32),
    width: f32,
    height: f32,
    room: LayoutBox,
    horizontal: PopoverPlacement,
    vertical: PopoverPlacement,
    gap: f32,
) -> LayoutBox {
    let anchor = LayoutBox::point(point.0, point.1);
    let along = |placement| {
        resolve_anchored_surface(
            anchor,
            width,
            height,
            room,
            placement,
            PopoverAlignment::Start,
            gap,
            AnchorOverflow::Shift,
        )
    };
    LayoutBox {
        x: along(horizontal).x,
        y: along(vertical).y,
        width,
        height,
    }
}

impl UiWorld {
    /// Page-space geometry of a [`MenuSurfaceVisual`] node, matching extraction.
    pub fn menu_surface_geometry(&self, id: StableNodeId) -> Option<MenuSurfaceGeometry> {
        self.query_visual_geometry::<MenuSurfaceVisual, _>(
            id,
            true,
            None,
            false,
            |visual, style| {
                let style = style?;
                let bounds = self.component_layout_box(id)?;
                let style_model = self.node_style_model(id);
                Some(visual.geometry_for(id, self, bounds, style, style_model, self.node_theme(id)))
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocumentId;
    use crate::LayoutViewport;
    use crate::framework::AppContext;
    use std::time::Duration;

    /// The popover's keyboard contract through the real key router: Enter on
    /// the trigger opens it, Escape closes it and gives focus back to the
    /// trigger, and with `close_on_escape(false)` Escape leaves it open.
    #[test]
    fn enter_opens_and_escape_closes_a_popover_from_the_keyboard() {
        use crate::view::{entity_ref, widget, with_refs};
        use crate::{Button, Stack};
        use nana_ui_input::{KeyInput, KeyState};
        fn press(context: &mut AppContext, key: &'static str) {
            let mut input = crate::HeadlessInput::bind(context, document());
            input
                .press(
                    context,
                    KeyInput::named(key, key, KeyState::Pressed, Default::default()),
                    None,
                    None,
                )
                .unwrap();
        }

        let mut context = AppContext::new();
        let root = context
            .create_component(document(), Stack::column(0.0))
            .unwrap();
        let (_, (popover, item)) = context
            .mount_view(root.stable_id(), || {
                let popover = entity_ref::<Popover>();
                let item = entity_ref::<Button>();
                with_refs(
                    widget(Popover::new().trigger("Options"))
                        .entity_ref(popover)
                        .children(widget(Button::new("Rename")).entity_ref(item)),
                    (popover, item),
                )
            })
            .unwrap();
        let layout = |context: &mut AppContext| {
            context
                .layout_document(document(), LayoutViewport::new(400.0, 300.0))
                .unwrap();
        };
        let open = |context: &AppContext| context.read(popover, |popover| popover.open).unwrap();
        layout(&mut context);
        assert!(context.focus_node(document(), popover.stable_id()).unwrap());
        press(&mut context, "Enter");
        layout(&mut context);
        assert!(open(&context));

        // From inside the panel, Escape closes it and focus returns.
        assert!(context.focus_node(document(), item.stable_id()).unwrap());
        press(&mut context, "Escape");
        assert!(!open(&context));
        assert_eq!(
            context.world().focused(document()),
            Some(popover.stable_id())
        );

        // A popover that keeps itself open on Escape does.
        context
            .update_component(popover, |popover, _| popover.close_on_escape = false)
            .unwrap();
        press(&mut context, "Enter");
        layout(&mut context);
        assert!(open(&context));
        press(&mut context, "Escape");
        assert!(open(&context));
    }

    #[test]
    fn compact_heading_tools_keep_their_targets_and_menu_anchor() {
        use crate::view::{entity_ref, widget, with_refs};
        use crate::{IconButton, Stack};
        use nana_ui_core::AlignSpec;

        let mut context = AppContext::new();
        let root = context
            .create_component(document(), Stack::row(2.0).align(AlignSpec::Center))
            .unwrap();
        let (_, (button, popover, menu)) = context
            .mount_view(root.stable_id(), || {
                let button = entity_ref::<IconButton>();
                let popover = entity_ref::<Popover>();
                let menu = entity_ref::<ActionMenu>();
                with_refs(
                    (
                        widget(IconButton::new(Icons::Add, "Add").compact(true)).entity_ref(button),
                        widget(
                            Popover::new()
                                .trigger_icon(Icons::Add, "Options")
                                .compact_trigger(true),
                        )
                        .entity_ref(popover),
                        widget(
                            ActionMenu::new()
                                .trigger_icon(Icons::Add, "More")
                                .compact_trigger(true)
                                .bare_trigger(true),
                        )
                        .entity_ref(menu)
                        .children(widget(crate::ActionMenuItem::new("Command"))),
                    ),
                    (button, popover, menu),
                )
            })
            .unwrap();
        context
            .layout_document(document(), LayoutViewport::new(280.0, 200.0))
            .unwrap();
        let ids = [button.stable_id(), popover.stable_id(), menu.stable_id()];
        let bounds: Vec<_> = ids
            .iter()
            .map(|id| context.world().layout_box(*id).unwrap())
            .collect();
        for bounds in &bounds {
            assert_eq!((bounds.width, bounds.height), (24.0, 24.0));
        }
        assert_eq!(
            context.world().layout_box(root.stable_id()).unwrap().height,
            24.0
        );
        assert!(context.activate_node(menu.stable_id()).unwrap());
        context
            .layout_document(document(), LayoutViewport::new(280.0, 200.0))
            .unwrap();
        assert!(context.read(menu, |menu| menu.popover.open).unwrap());
        assert_eq!(
            context.world().layout_box(menu.stable_id()).unwrap(),
            bounds[2]
        );
        context
            .update_component(button, |button, _| button.disabled = true)
            .unwrap();
        assert!(!context.activate_icon_button(button).unwrap());
        context
            .update_component(button, |button, _| {
                button.disabled = false;
                button.compact = false;
            })
            .unwrap();
        context
            .layout_document(document(), LayoutViewport::new(280.0, 200.0))
            .unwrap();
        assert_eq!(
            context
                .world()
                .layout_box(button.stable_id())
                .unwrap()
                .height,
            UI_METRICS.icon_button_size
        );
    }

    #[test]
    fn triggers_follow_the_parent_rows_cross_axis_alignment() {
        use crate::view::{entity_ref, widget, with_refs};
        use nana_ui_core::AlignSpec;

        for align in [AlignSpec::Start, AlignSpec::Center, AlignSpec::End] {
            for bare in [false, true] {
                let mut context = AppContext::new();
                let root = context
                    .create_component(
                        document(),
                        crate::Stack::row(8.0)
                            .width(LengthSpec::Px(400.0))
                            .height(LengthSpec::Px(48.0))
                            .padding(6.0)
                            .align(align),
                    )
                    .unwrap();
                let (_, (text, icon, content, menu)) = context
                    .mount_view(root.stable_id(), || {
                        let text = entity_ref::<Popover>();
                        let icon = entity_ref::<Popover>();
                        let content = entity_ref::<Popover>();
                        let menu = entity_ref::<ActionMenu>();
                        with_refs(
                            (
                                widget(Popover::new().trigger("Text").bare_trigger(bare))
                                    .entity_ref(text),
                                widget(
                                    Popover::new()
                                        .trigger_icon(Icons::Add, "Icon")
                                        .bare_trigger(bare),
                                )
                                .entity_ref(icon),
                                widget(Popover::new().trigger("Content").bare_trigger(bare))
                                    .entity_ref(content)
                                    .trigger(widget(
                                        crate::Stack::row(0.0)
                                            .width(LengthSpec::Px(14.0))
                                            .height(LengthSpec::Px(14.0)),
                                    )),
                                widget(ActionMenu::new().trigger("Menu").bare_trigger(bare))
                                    .entity_ref(menu),
                            ),
                            (text, icon, content, menu),
                        )
                    })
                    .unwrap();
                context
                    .layout_document(document(), LayoutViewport::new(400.0, 100.0))
                    .unwrap();
                let expected_y = match align {
                    AlignSpec::Start => 6.0,
                    AlignSpec::Center => 10.0,
                    AlignSpec::End => 14.0,
                    _ => unreachable!(),
                };
                for id in [
                    text.stable_id(),
                    icon.stable_id(),
                    content.stable_id(),
                    menu.stable_id(),
                ] {
                    let bounds = context.world().layout_box(id).unwrap();
                    assert!((bounds.height - TRIGGER_HEIGHT).abs() < 0.01, "{bounds:?}");
                    assert!(
                        (bounds.y - expected_y).abs() < 0.01,
                        "{align:?}, bare={bare}: {bounds:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn content_triggers_keep_their_intrinsic_width_in_stretch_columns() {
        use crate::view::widget;

        for bare in [false, true] {
            let mut context = AppContext::new();
            let root = context
                .create_component(
                    document(),
                    crate::Stack::column(0.0).width(LengthSpec::Fill),
                )
                .unwrap();
            context
                .mount_view(root.stable_id(), || {
                    widget(Popover::new().trigger("Content").bare_trigger(bare)).trigger(widget(
                        crate::Stack::row(0.0)
                            .width(LengthSpec::Px(40.0))
                            .height(LengthSpec::Px(14.0)),
                    ))
                })
                .unwrap();
            context
                .layout_document(document(), LayoutViewport::new(400.0, 100.0))
                .unwrap();
            let trigger = context.world().node(root.stable_id()).unwrap().children[0];
            let bounds = context.world().layout_box(trigger).unwrap();
            let expected_width = 40.0
                + UI_METRICS.control_padding_x * 2.0
                + if bare {
                    0.0
                } else {
                    nana_ui_core::HAIRLINE * 2.0
                };
            assert!(
                (bounds.width - expected_width).abs() < 0.01,
                "bare={bare}: {bounds:?}"
            );
        }
    }

    /// The hanging surface opens `gap` below the trigger's box, not below
    /// the first frame of the trigger's open animation.
    #[test]
    fn the_surface_hangs_a_gap_below_the_trigger_box() {
        let mut context = AppContext::new();
        let popover = context
            .create_component(document(), Popover::new().trigger("Details").open(true))
            .unwrap();
        let body = context
            .create_component(document(), crate::Text::new("Inspector content"))
            .unwrap();
        context.append_child(popover, body).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(420.0, 200.0))
            .unwrap();
        let trigger = context.world().layout_box(popover.stable_id()).unwrap();
        let surface = hanging_surface(context.world(), popover.stable_id()).unwrap();
        assert!(
            (surface.y - (trigger.y + trigger.height + POPOVER_GAP)).abs() < 0.01,
            "trigger {trigger:?}, surface {surface:?}"
        );
    }

    /// An open popover's hanging surface is sized from its items: an item
    /// whose box changes repaints and re-hit-tests the surface too.
    #[test]
    fn an_item_that_resizes_repaints_the_hanging_surface() {
        let mut context = AppContext::new();
        let popover = context
            .create_component(
                document(),
                Popover::new().trigger("Details").width(240.0).open(true),
            )
            .unwrap();
        let body = context
            .create_component(
                document(),
                crate::Stack::column(0.0).height(LengthSpec::Px(40.0)),
            )
            .unwrap();
        context.append_child(popover, body).unwrap();
        let viewport = LayoutViewport::new(320.0, 400.0);
        context.layout_document(document(), viewport).unwrap();
        let _ = context.take_system_work();

        context
            .update_component(body, |stack, _| {
                *stack = crate::Stack::column(0.0).height(LengthSpec::Px(120.0));
            })
            .unwrap();
        context.layout_document(document(), viewport).unwrap();
        let work = context.take_system_work();
        assert!(work.render_extraction.contains(&popover.stable_id()));
        assert!(work.input_hit_test.contains(&popover.stable_id()));
    }

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    /// The card is the union of its items' boxes. Once the close motion has
    /// finished, that union is empty: the items have left the branch, and a
    /// leftover box must not keep the surface painted on the trigger.
    #[test]
    fn a_closed_menu_drops_its_hanging_surface() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ActionMenu::new().trigger_icon(crate::Icons::Settings, "播放设置"),
            )
            .unwrap();
        let item = context
            .create_component(document(), crate::ActionMenuItem::new("剧场"))
            .unwrap();
        context.append_child(menu, item).unwrap();
        let viewport = LayoutViewport::new(480.0, 800.0);
        let layout = |context: &mut AppContext| {
            context.layout_document(document(), viewport).unwrap();
        };
        layout(&mut context);
        context.toggle_action_menu(menu).unwrap();
        layout(&mut context);
        let open_surface = context
            .world()
            .menu_surface_geometry(menu.stable_id())
            .expect("open menu geometry")
            .surface;
        assert!(
            open_surface.width > 1.0 && open_surface.height > 1.0,
            "{open_surface:?}"
        );
        context.toggle_action_menu(menu).unwrap();
        context.advance_animations(Duration::from_millis(400));
        layout(&mut context);
        let closed_surface = context
            .world()
            .menu_surface_geometry(menu.stable_id())
            .expect("closed menu geometry")
            .surface;
        assert!(
            closed_surface.width <= 1.0 && closed_surface.height <= 1.0,
            "card still painted: {closed_surface:?}"
        );
        assert!(!context.read(menu, |menu| menu.popover.open).unwrap());
    }

    #[test]
    fn choosing_an_item_closes_the_menu_that_offered_it() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(document(), ActionMenu::new().trigger("Actions").open(true))
            .unwrap();
        let item = context
            .create_component(document(), crate::ActionMenuItem::new("Rename"))
            .unwrap();
        context.append_child(menu, item).unwrap();
        assert!(context.activate_action_menu_item(item).unwrap());
        assert!(!context.read(menu, |menu| menu.popover.open).unwrap());
    }

    #[test]
    fn first_action_item_beats_later_siblings_under_bottom_placement() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                crate::ActionMenu::new().trigger("Actions").open(true),
            )
            .unwrap();
        let first = context
            .create_component(document(), crate::ActionMenuItem::new("First"))
            .unwrap();
        let last = context
            .create_component(document(), crate::ActionMenuItem::new("Last"))
            .unwrap();
        context.append_child(menu, first).unwrap();
        context.append_child(menu, last).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 600.0))
            .unwrap();
        context.rebuild_hit_test(document());
        let first_id = first.stable_id();
        let first_box = context.world().component_layout_box(first_id).unwrap();
        let last_box = context
            .world()
            .canonical_layout_box(last.stable_id())
            .unwrap();
        assert!(
            last_box.y > first_box.y,
            "items stack below the trigger: first={first_box:?} last={last_box:?}"
        );
        let hit = context.pointer_target(
            document(),
            first_box.x + first_box.width / 2.0,
            first_box.y + first_box.height / 2.0,
        );
        assert_eq!(
            hit,
            Some(first_id),
            "first={first_box:?} last={last_box:?} hit={hit:?}"
        );
    }

    /// The trigger is the only pressable affordance a closed menu has, so it
    /// must carry its own background rather than reading as bare text.
    #[test]
    fn a_closed_trigger_paints_pressable_button_chrome() {
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        let id = StableNodeId::new(1).unwrap();
        queue.create(
            id,
            document(),
            NodeKind::Element {
                tag: "action-menu".into(),
            },
        );
        queue.write_layout(
            id,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 80.0,
                height: TRIGGER_HEIGHT,
            },
        );
        queue.set_style(id, trigger_button_style());
        // The label is the node's text, as the projection writes it; layout
        // publishes its lane as the trigger's text part (#205).
        queue.set_text(
            id,
            crate::TextContent {
                value: "Actions".into(),
            },
        );
        queue.set_widget_visual(
            id,
            Some(MenuSurfaceVisual {
                kind: MenuSurfaceKind::ActionMenu,
                open: false,
                trigger: Some(Arc::from("Actions")),
                trigger_icon: None,
                trigger_trailing_icon: None,
                trigger_image: None,
                gap: 0.0,
                overlay: None,
                query: None,
                rows: Arc::from([]),
                highlighted: None,
                scroll: SelectMenuScroll::default(),
            }),
        );
        world.commit(queue).unwrap();
        world.resolve_styles(&[id]).unwrap();
        let geometry = world
            .menu_surface_geometry(id)
            .expect("expected menu surface geometry");
        let chrome = geometry.trigger_surface.expect("trigger chrome");
        let idle = chrome.background.expect("trigger has a filled surface");
        assert_eq!(chrome.bounds.height, TRIGGER_HEIGHT);
        let label = geometry.trigger.expect("trigger label");
        assert!(label.bounds.x > 0.0, "label sits inside the button padding");

        world.set_pointer_hover(document(), 1, Some(id)).unwrap();
        world.advance_animations(nana_ui_core::motion::HOVER_COLOR);
        world.resolve_styles(&[id]).unwrap();
        let geometry = world
            .menu_surface_geometry(id)
            .expect("expected menu surface geometry");
        let hovered = geometry
            .trigger_surface
            .expect("trigger chrome")
            .background
            .expect("hovered trigger stays filled");
        assert_ne!(idle, hovered, "the trigger answers the pointer");
    }

    /// The trigger and the surface share one box, so a closed menu whose items
    /// still took part in layout would be stretched to their width.
    #[test]
    fn a_closed_menu_keeps_its_items_out_of_the_layout() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(document(), ActionMenu::new().trigger("Actions"))
            .unwrap();
        let item = context
            .create_component(document(), crate::ActionMenuItem::new("Rename"))
            .unwrap();
        context.append_child(menu, item).unwrap();
        let omits_box = |context: &AppContext| {
            context
                .world()
                .layout_style(item.stable_id())
                .unwrap()
                .omits_box()
        };
        assert!(omits_box(&context));
        context.toggle_action_menu(menu).unwrap();
        assert!(!omits_box(&context));
    }

    #[test]
    fn popover_closed_keeps_the_trigger_and_open_reserves_surface_padding() {
        let mut context = AppContext::new();
        let popover = context
            .create_component(document(), Popover::new().trigger("Details"))
            .unwrap();
        let id = popover.stable_id();
        assert!(matches!(
            context.world().widget_visual_as::<MenuSurfaceVisual>(id),
            Some(MenuSurfaceVisual {
                kind: MenuSurfaceKind::Popover,
                trigger: Some(label),
                ..
            }) if label.as_ref() == "Details"
        ));
        let closed = context.world().node_style(id).unwrap();
        assert!(!closed.layout.hidden);
        assert_eq!(
            closed.control_height_step(),
            Some(nana_ui_core::ControlHeight::Exact(
                nana_ui_core::ControlSize::Small
            ))
        );
        assert_eq!(
            context.world().extract_nodes(&[id])[0]
                .source_style
                .layout
                .height,
            Some(LengthSpec::Px(TRIGGER_HEIGHT))
        );
        // A closed trigger is a pressable button, not bare text.
        assert_eq!(closed.background_role(), Some(SemanticColorRole::Subtle));
        assert_eq!(closed.border_role(), Some(SemanticColorRole::BorderSoft));
        assert!(closed.interaction.hovered.background.is_some());
        assert!(closed.interaction.pressed.background.is_some());
        assert!(
            matches!(closed.layout.width, None | Some(LengthSpec::Shrink)),
            "trigger sizes to its label"
        );
        context
            .update_component(popover, |popover, _| {
                popover.open = true;
            })
            .unwrap();
        let open = context.world().node_style(id).unwrap();
        assert_eq!(
            context.world().extract_nodes(&[id])[0]
                .source_style
                .layout
                .height,
            Some(LengthSpec::Px(TRIGGER_HEIGHT))
        );
        assert_eq!(open.background_role(), Some(SemanticColorRole::Subtle));
        assert_eq!(open.layout.position, PositionSpec::Static);
    }

    /// A bare icon trigger is an empty glyph at rest. The wash appears only
    /// while the pointer is on it, and again while the surface is open.
    #[test]
    fn bare_icon_trigger_rests_without_a_fill_and_washes_on_hover() {
        let mut context = AppContext::new();
        let popover = context
            .create_component(
                document(),
                Popover::new()
                    .trigger_icon(Icons::Add, "更多")
                    .bare_trigger(true),
            )
            .unwrap();
        let id = popover.stable_id();
        let closed = context.world().node_style(id).unwrap();
        assert_eq!(closed.background_role(), None);
        assert_eq!(closed.border_role(), None);
        assert_eq!(closed.layout.border_width, Some(0.0));
        assert_eq!(
            closed.interaction.hovered.background,
            Some(SemanticColorRole::Hover)
        );
        assert_eq!(
            closed.interaction.pressed.background,
            Some(SemanticColorRole::Active)
        );
        let layout = &context.world().extract_nodes(&[id])[0].source_style.layout;
        assert_eq!(layout.min_width, Some(LengthSpec::Px(TRIGGER_HEIGHT)));
        assert_eq!(layout.min_height, Some(LengthSpec::Px(TRIGGER_HEIGHT)));

        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        let geometry_id = StableNodeId::new(1).unwrap();
        queue.create(
            geometry_id,
            document(),
            NodeKind::Element {
                tag: "popover".into(),
            },
        );
        queue.write_layout(
            geometry_id,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: TRIGGER_HEIGHT,
                height: TRIGGER_HEIGHT,
            },
        );
        queue.set_style(
            geometry_id,
            bare_trigger_style(trigger_icon_button_style(), false),
        );
        queue.set_widget_visual(
            geometry_id,
            Some(MenuSurfaceVisual {
                kind: MenuSurfaceKind::Popover,
                open: false,
                trigger: None,
                trigger_icon: Some(Icons::Add),
                trigger_trailing_icon: None,
                trigger_image: None,
                gap: 0.0,
                overlay: None,
                query: None,
                rows: Arc::from([]),
                highlighted: None,
                scroll: SelectMenuScroll::default(),
            }),
        );
        world.commit(queue).unwrap();
        world.resolve_styles(&[geometry_id]).unwrap();
        let chrome = world
            .menu_surface_geometry(geometry_id)
            .expect("expected menu surface geometry")
            .trigger_surface
            .expect("trigger chrome");
        assert!(
            chrome.background.is_none(),
            "a bare trigger has no resting fill"
        );
        assert!(chrome.border.is_none(), "a bare trigger has no border");

        world
            .set_pointer_hover(document(), 1, Some(geometry_id))
            .unwrap();
        world.advance_animations(nana_ui_core::motion::HOVER_COLOR);
        world.resolve_styles(&[geometry_id]).unwrap();
        let trigger_surface = world
            .menu_surface_geometry(geometry_id)
            .expect("expected menu surface geometry")
            .trigger_surface;
        assert!(
            trigger_surface
                .expect("trigger chrome")
                .background
                .is_some(),
            "hover washes the bare trigger"
        );

        context
            .update_component(popover, |popover, _| {
                popover.open = true;
            })
            .unwrap();
        let open = context.world().node_style(id).unwrap();
        assert_eq!(open.background_role(), Some(SemanticColorRole::Hover));
        assert_eq!(open.border_role(), None);
    }

    #[test]
    fn trigger_icon_swaps_the_label_for_an_accessible_glyph_trigger() {
        let mut context = AppContext::new();
        let menu = context
            .create_component(
                document(),
                ActionMenu::new().trigger_icon(Icons::Add, "添加"),
            )
            .unwrap();
        let id = menu.stable_id();
        assert!(matches!(
            context.world().widget_visual_as::<MenuSurfaceVisual>(id),
            Some(MenuSurfaceVisual {
                trigger: Some(trigger),
                trigger_icon: Some(icon),
                ..
            }) if trigger.as_ref() == "添加" && *icon == Icons::Add
        ));
        // The label stays the accessible name only; the icon trigger measures
        // no text and its hit target is the square trigger box.
        assert!(context.world().text(id).is_none_or(|text| text.is_empty()));
        let layout = &context.world().extract_nodes(&[id])[0].source_style.layout;
        assert_eq!(layout.min_width, Some(LengthSpec::Px(TRIGGER_HEIGHT)));
        assert_eq!(layout.min_height, Some(LengthSpec::Px(TRIGGER_HEIGHT)));
    }

    /// The icon trigger's glyph must center geometrically in the chrome, not
    /// ride text line metrics — bare symbols ride high inside their em box.
    #[test]
    fn an_icon_trigger_centers_its_glyph_in_the_chrome() {
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        let id = StableNodeId::new(1).unwrap();
        queue.create(
            id,
            document(),
            NodeKind::Element {
                tag: "action-menu".into(),
            },
        );
        queue.write_layout(
            id,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: TRIGGER_HEIGHT,
                height: TRIGGER_HEIGHT,
            },
        );
        queue.set_style(id, trigger_icon_button_style());
        queue.set_widget_visual(
            id,
            Some(MenuSurfaceVisual {
                kind: MenuSurfaceKind::ActionMenu,
                open: false,
                trigger: None,
                trigger_icon: Some(Icons::Add),
                trigger_trailing_icon: None,
                trigger_image: None,
                gap: 0.0,
                overlay: None,
                query: None,
                rows: Arc::from([]),
                highlighted: None,
                scroll: SelectMenuScroll::default(),
            }),
        );
        world.commit(queue).unwrap();
        world.resolve_styles(&[id]).unwrap();
        let MenuSurfaceGeometry {
            trigger,
            trigger_icon,
            trigger_surface,
            ..
        } = world
            .menu_surface_geometry(id)
            .expect("expected menu surface geometry");
        assert!(trigger.is_none(), "icon trigger carries no text region");
        let (icon, icon_bounds) = trigger_icon.expect("trigger glyph box");
        assert_eq!(icon, Icons::Add);
        let chrome = trigger_surface.expect("trigger chrome").bounds;
        assert_eq!(
            icon_bounds.x + icon_bounds.width / 2.0,
            chrome.x + chrome.width / 2.0
        );
        assert_eq!(
            icon_bounds.y + icon_bounds.height / 2.0,
            chrome.y + chrome.height / 2.0
        );
    }

    /// `trigger_icon_size` reaches the glyph box through the trigger's
    /// overlay, centred like the standard glyph; without it the glyph keeps
    /// the standard size.
    #[test]
    fn an_icon_triggers_glyph_takes_the_size_it_was_given() {
        let glyph_for = |size: Option<f32>| {
            let mut world = UiWorld::new();
            let mut queue = MutationQueue::new();
            let id = StableNodeId::new(1).unwrap();
            queue.create(
                id,
                document(),
                NodeKind::Element {
                    tag: "action-menu".into(),
                },
            );
            queue.write_layout(
                id,
                LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: TRIGGER_HEIGHT,
                    height: TRIGGER_HEIGHT,
                },
            );
            queue.set_style(id, trigger_icon_button_style());
            queue.set_widget_visual(
                id,
                Some(MenuSurfaceVisual {
                    kind: MenuSurfaceKind::ActionMenu,
                    open: false,
                    trigger: None,
                    trigger_icon: Some(Icons::Add),
                    trigger_trailing_icon: None,
                    trigger_image: None,
                    gap: 0.0,
                    overlay: Some(crate::TriggeredMenuOverlay {
                        placement: PopoverPlacement::Bottom,
                        alignment: PopoverAlignment::Start,
                        width: ACTION_MENU_WIDTH,
                        padding: 0.0,
                        gap: 0.0,
                        trigger_content: None,
                        trigger_icon_size: size,
                        trigger_label_gap: None,
                        overlay_mount: nana_ui_core::OverlayMount::NearestModal,
                        hover_bridge: false,
                        fit_content: false,
                        submenu: false,
                        bare_surface: false,
                        viewport_inset: 0.0,
                    }),
                    query: None,
                    rows: Arc::from([]),
                    highlighted: None,
                    scroll: SelectMenuScroll::default(),
                }),
            );
            world.commit(queue).unwrap();
            world.resolve_styles(&[id]).unwrap();
            let trigger_icon = world
                .menu_surface_geometry(id)
                .expect("expected menu surface geometry")
                .trigger_icon;
            trigger_icon.expect("trigger glyph box").1
        };
        let standard = glyph_for(None);
        assert_eq!(standard.width, TRIGGER_ICON_SIZE.min(TRIGGER_HEIGHT));
        let sized = glyph_for(Some(16.0));
        assert_eq!((sized.width, sized.height), (16.0, 16.0));
        assert_eq!(sized.x + sized.width / 2.0, TRIGGER_HEIGHT / 2.0);
        assert_eq!(sized.y + sized.height / 2.0, TRIGGER_HEIGHT / 2.0);
        // the builder forwards it, and ignores a size that is not one
        let menu = ActionMenu::new()
            .trigger_icon_size(16.0)
            .trigger_icon_size(-1.0);
        assert_eq!(menu.popover.trigger_icon_size, Some(16.0));
    }

    #[test]
    fn action_menu_defaults_start_alignment_and_compact_padding() {
        let menu = ActionMenu::new();
        assert_eq!(menu.popover.alignment, PopoverAlignment::Start);
        assert_eq!(menu.popover.gap, ACTION_MENU_GAP);
        assert_eq!(menu.popover.width, ACTION_MENU_WIDTH);
        assert_eq!(menu.popover.padding, ACTION_MENU_PADDING);
    }

    #[test]
    fn popover_origin_flips_to_the_side_with_room_then_clamps() {
        let viewport = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 120.0,
        };
        let origin = |trigger, placement| {
            resolve_popover_origin(
                trigger,
                80.0,
                60.0,
                viewport,
                placement,
                PopoverAlignment::Center,
                6.0,
            )
        };
        // No room below the trigger, room above: it opens upward, and the
        // cross axis clamps into the viewport.
        let low = LayoutBox {
            x: 90.0,
            y: 80.0,
            width: 20.0,
            height: 20.0,
        };
        assert_eq!(origin(low, PopoverPlacement::Bottom), (40.0, 14.0));
        // No room to the left, room to the right: it opens rightward.
        let tight = LayoutBox {
            x: 4.0,
            y: 4.0,
            width: 20.0,
            height: 20.0,
        };
        assert_eq!(origin(tight, PopoverPlacement::Left), (30.0, 0.0));
        // Room on the requested side: no flip.
        assert_eq!(origin(tight, PopoverPlacement::Bottom), (0.0, 30.0));
        // Room on neither side: it keeps the requested side and is clamped
        // over the trigger rather than leaving the viewport.
        let middle = LayoutBox {
            x: 50.0,
            y: 50.0,
            width: 20.0,
            height: 20.0,
        };
        assert_eq!(origin(middle, PopoverPlacement::Bottom), (20.0, 60.0));
    }

    /// An open menu's items leave the host row: the trigger keeps the closed
    /// box, neighbours stay put, and the panel hangs below the trigger.
    #[test]
    fn an_open_menu_stops_participating_in_its_host_layout() {
        let mut context = AppContext::new();
        let row = context
            .create_component(document(), crate::Stack::row(8.0))
            .unwrap();
        let sibling = context
            .create_component(document(), crate::Button::new("侧边"))
            .unwrap();
        let slot = context
            .create_component(document(), crate::Stack::column(4.0))
            .unwrap();
        let menu = context
            .create_component(document(), ActionMenu::new().trigger("询问"))
            .unwrap();
        context.append_child(row, sibling).unwrap();
        context.append_child(row, slot).unwrap();
        context.append_child(slot, menu).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 600.0))
            .unwrap();
        let closed_slot = context
            .world()
            .canonical_layout_box(slot.stable_id())
            .unwrap();
        let closed_sibling = context
            .world()
            .canonical_layout_box(sibling.stable_id())
            .unwrap();
        let closed_trigger = context
            .world()
            .canonical_layout_box(menu.stable_id())
            .unwrap();

        context
            .update_component(menu, |menu, _| {
                menu.popover.open = true;
            })
            .unwrap();
        let item = context
            .create_component(document(), crate::ActionMenuItem::new("只读"))
            .unwrap();
        context.append_child(menu, item).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 600.0))
            .unwrap();

        let open_trigger = context
            .world()
            .canonical_layout_box(menu.stable_id())
            .unwrap();
        let open_slot = context
            .world()
            .canonical_layout_box(slot.stable_id())
            .unwrap();
        let open_item = context
            .world()
            .canonical_layout_box(item.stable_id())
            .unwrap();
        let style = context.world().node_style(menu.stable_id()).unwrap();
        assert_eq!(style.layout.position, PositionSpec::Static);
        assert_eq!(open_trigger, closed_trigger);
        assert_eq!(open_slot, closed_slot);
        assert_eq!(
            context
                .world()
                .canonical_layout_box(sibling.stable_id())
                .unwrap(),
            closed_sibling
        );
        assert!(
            open_item.y >= open_trigger.y + open_trigger.height + ACTION_MENU_GAP - 1.0,
            "panel hangs below the trigger: trigger={open_trigger:?} item={open_item:?}"
        );
        let scroll_port = context.menu_scroll_port(menu.stable_id()).unwrap();
        let scroll_style = context.world().layout_style(scroll_port).unwrap();
        assert_eq!(scroll_style.position, PositionSpec::Fixed);
    }

    /// `Top` placement anchors the panel above the trigger: the trigger stays
    /// in place and the item column sits one gap above it.
    #[test]
    fn top_placement_opens_the_surface_above_its_slot() {
        let mut context = AppContext::new();
        let column = context
            .create_component(document(), crate::Stack::column(0.0))
            .unwrap();
        let spacer = context
            .create_component(
                document(),
                crate::Stack::column(0.0).height(LengthSpec::Px(240.0)),
            )
            .unwrap();
        let row = context
            .create_component(document(), crate::Stack::row(8.0))
            .unwrap();
        let slot = context
            .create_component(document(), crate::Stack::column(4.0))
            .unwrap();
        let menu = context
            .create_component(
                document(),
                ActionMenu::new()
                    .trigger("工作树")
                    .placement(PopoverPlacement::Top),
            )
            .unwrap();
        context.append_child(column, spacer).unwrap();
        context.append_child(column, row).unwrap();
        context.append_child(row, slot).unwrap();
        context.append_child(slot, menu).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 600.0))
            .unwrap();
        let closed_trigger = context
            .world()
            .canonical_layout_box(menu.stable_id())
            .unwrap();

        context
            .update_component(menu, |menu, _| {
                menu.popover.open = true;
            })
            .unwrap();
        let item = context
            .create_component(document(), crate::ActionMenuItem::new("当前仓库"))
            .unwrap();
        context.append_child(menu, item).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(800.0, 600.0))
            .unwrap();

        let open_trigger = context
            .world()
            .canonical_layout_box(menu.stable_id())
            .unwrap();
        let open_item = context
            .world()
            .canonical_layout_box(item.stable_id())
            .unwrap();
        assert_eq!(
            open_trigger, closed_trigger,
            "trigger stays in the host row"
        );
        assert!(
            open_item.y + open_item.height <= open_trigger.y - ACTION_MENU_GAP + 1.0,
            "panel opens above the trigger: trigger={open_trigger:?} item={open_item:?}"
        );
    }

    /// The `Menu` button kind paints the trigger chrome so an app-built menu
    /// button and an in-place action-menu trigger read as one control.
    #[test]
    fn menu_button_kind_paints_menu_trigger_chrome() {
        let mut context = AppContext::new();
        let button = context
            .create_component(
                document(),
                crate::Button::new("询问").kind(nana_ui_core::ButtonKind::Menu),
            )
            .unwrap();
        let style = context.world().node_style(button.stable_id()).unwrap();
        assert_eq!(
            style.background_role(),
            Some(nana_ui_core::SemanticColorRole::Subtle)
        );
        assert_eq!(
            style.border_role(),
            Some(nana_ui_core::SemanticColorRole::BorderSoft)
        );
        assert_eq!(
            style.interaction.hovered.background,
            Some(nana_ui_core::SemanticColorRole::Hover)
        );
    }

    #[test]
    fn scrolled_popover_overlay_hit_matches_accessibility_bounds() {
        let mut context = AppContext::new();
        let page = context
            .create_component(
                document(),
                crate::ScrollView::new(crate::ScrollAxes::Vertical).style(
                    crate::Stack::column(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Px(240.0))
                        .node_style(),
                ),
            )
            .unwrap();
        let column = context
            .create_component(
                document(),
                crate::Stack::column(0.0).width(LengthSpec::Fill),
            )
            .unwrap();
        let spacer = context
            .create_component(
                document(),
                crate::Stack::column(0.0).height(LengthSpec::Px(400.0)),
            )
            .unwrap();
        let popover = context
            .create_component(
                document(),
                Popover::new().trigger("选择草稿").width(240.0).open(true),
            )
            .unwrap();
        context.append_child(page, column).unwrap();
        context.append_child(column, spacer).unwrap();
        context.append_child(column, popover).unwrap();
        let overlay = context
            .create_component(
                document(),
                crate::ScrollView::new(crate::ScrollAxes::Vertical).style(
                    crate::Stack::column(0.0)
                        .width(LengthSpec::Fill)
                        .height(LengthSpec::Px(200.0))
                        .node_style(),
                ),
            )
            .unwrap();
        let list = context
            .create_component(
                document(),
                crate::Stack::column(6.0).width(LengthSpec::Fill),
            )
            .unwrap();
        context.append_child(popover, overlay).unwrap();
        context.append_child(overlay, list).unwrap();
        let mut last = None;
        for index in 0..24 {
            let item = context
                .create_component(document(), crate::Button::new(format!("草稿 {index}")))
                .unwrap();
            context.append_child(list, item).unwrap();
            last = Some(item);
        }
        let last = last.unwrap();
        let viewport = LayoutViewport::new(320.0, 400.0);
        context.layout_document(document(), viewport).unwrap();
        context
            .scroll_to(page, crate::ScrollOffset { x: 0.0, y: 160.0 })
            .unwrap();
        context
            .scroll_to(
                overlay,
                crate::ScrollOffset {
                    x: 0.0,
                    y: 1_000_000.0,
                },
            )
            .unwrap();
        context.layout_document(document(), viewport).unwrap();
        context.rebuild_hit_test(document());
        assert_eq!(
            context.world().scroll_offset(page.stable_id()).map(|o| o.y),
            Some(160.0)
        );
        let last_id = last.stable_id();
        let bounds = context
            .world()
            .project_accessibility_in_viewport(document())
            .into_iter()
            .find(|entry| entry.id == last_id)
            .expect("last item is accessible")
            .bounds;
        let hit = context.pointer_target(
            document(),
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        );
        assert_eq!(
            hit,
            Some(last_id),
            "overlay a11y center must ignore ancestor page scroll: {bounds:?} -> {hit:?}"
        );
    }

    /// The trigger's background, at rest and with the pointer over it, for a
    /// node styled `style`.
    fn trigger_wash(style: NodeStyle) -> ([f32; 4], [f32; 4]) {
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        let id = StableNodeId::new(1).unwrap();
        queue.create(
            id,
            document(),
            NodeKind::Element {
                tag: "popover".into(),
            },
        );
        queue.write_layout(
            id,
            LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 120.0,
                height: TRIGGER_HEIGHT,
            },
        );
        queue.set_style(id, style);
        queue.set_widget_visual(
            id,
            Some(MenuSurfaceVisual {
                kind: MenuSurfaceKind::Popover,
                open: false,
                trigger: Some(Arc::from("Actions")),
                trigger_icon: None,
                trigger_trailing_icon: None,
                trigger_image: None,
                gap: 0.0,
                overlay: None,
                query: None,
                rows: Arc::from([]),
                highlighted: None,
                scroll: SelectMenuScroll::default(),
            }),
        );
        world.commit(queue).unwrap();
        fn background(world: &mut UiWorld, id: StableNodeId) -> [f32; 4] {
            world.resolve_styles(&[id]).unwrap();
            let chrome = world
                .menu_surface_geometry(id)
                .expect("expected trigger chrome")
                .trigger_surface
                .expect("expected trigger chrome");
            chrome.background.expect("a filled trigger")
        }
        let idle = background(&mut world, id);
        world.set_pointer_hover(document(), 1, Some(id)).unwrap();
        world.advance_animations(nana_ui_core::motion::HOVER_COLOR);
        (idle, background(&mut world, id))
    }

    #[test]
    fn a_trigger_style_is_written_over_the_recipe_not_instead_of_it() {
        let mut over = NodeStyle::default();
        over.layout_mut().width = Some(LengthSpec::Px(120.0));
        let mut context = AppContext::new();
        let popover = context
            .create_component(
                document(),
                Popover::new()
                    .trigger("Actions")
                    .trigger_style(over.clone()),
            )
            .unwrap();
        let id = popover.stable_id();
        let recipe = trigger_button_style();
        for open in [false, true, false] {
            context
                .update_component(popover, |popover, _| popover.open = open)
                .unwrap();
            let style = context.world().node_style(id).unwrap();
            assert_eq!(style.layout.width, Some(LengthSpec::Px(120.0)));
            // All it left unset is the recipe's: chrome, corners, height,
            // inset and the hover and press washes.
            assert_eq!(style.layout.border_width, recipe.layout.border_width);
            assert_eq!(
                (
                    style.background_role(),
                    style.border_role(),
                    style.radius_tier()
                ),
                (
                    recipe.background_role(),
                    recipe.border_role(),
                    recipe.radius_tier()
                )
            );
            assert_eq!(
                (style.control_height_step(), style.control_padding_x_step()),
                (
                    recipe.control_height_step(),
                    recipe.control_padding_x_step()
                )
            );
            assert_eq!(style.interaction, recipe.interaction);
            // The surface keeps its own width and padding.
            assert_eq!(
                context
                    .read(popover, |popover| (popover.width, popover.padding))
                    .unwrap(),
                (POPOVER_WIDTH, POPOVER_PADDING)
            );
        }
        // And the trigger still answers the pointer.
        let (idle, hovered) = trigger_wash(context.world().node_style(id).unwrap().clone());
        assert_ne!(idle, hovered, "hover still washes the trigger");
        // A hover wash of its own replaces the recipe's, and only that one.
        over.interaction.hovered.background = Some(SemanticColorRole::Selected);
        let style = trigger_button_style().overlaid(&over);
        assert_eq!(
            style.interaction.hovered.background,
            Some(SemanticColorRole::Selected)
        );
        assert_eq!(
            style.interaction.pressed.background,
            Some(SemanticColorRole::Active)
        );
    }

    #[test]
    fn a_number_the_trigger_style_writes_wins_over_the_recipe_step() {
        let mut over = NodeStyle::default();
        {
            let layout = over.layout_mut();
            layout.border_radius = Some(18.0);
            layout.height = Some(LengthSpec::Px(36.0));
            layout.padding_left = Some(LengthSpec::Px(4.0));
            layout.border_width = Some(2.0);
        }
        let style = trigger_button_style().overlaid(&over);
        // A step would resolve over the number; the recipe's give way.
        assert_eq!(style.radius_tier(), None);
        // So does the recipe's hairline expression.
        assert_eq!(style.layout.border_width, Some(2.0));
        assert_eq!(style.layout.theme.border_width, None);
        assert_eq!(style.layout.border_radius, Some(18.0));
        assert_eq!(style.control_height_step(), None);
        assert_eq!(style.layout.height, Some(LengthSpec::Px(36.0)));
        assert_eq!(style.control_padding_x_step(), None);
        // Per-corner radii take the step's place too; a step of its own wins.
        let mut corners = NodeStyle::default();
        corners.layout_mut().paint.border_radii = Some([LengthSpec::Px(2.0); 4]);
        assert_eq!(
            trigger_button_style().overlaid(&corners).radius_tier(),
            None
        );
        let mut tier = NodeStyle::default();
        tier.set_radius(Some(nana_ui_core::RadiusTier::Lg));
        assert_eq!(
            trigger_button_style().overlaid(&tier).radius_tier(),
            Some(nana_ui_core::RadiusTier::Lg)
        );
    }

    #[test]
    fn a_trigger_style_keeps_a_compact_content_trigger_fitted_to_its_content() {
        let mut context = AppContext::new();
        let well = context
            .create_component(document(), crate::Stack::row(0.0))
            .unwrap();
        let mut over = NodeStyle::default();
        over.set_background(Some(SemanticColorRole::Selected));
        let popover = context
            .create_component(
                document(),
                Popover::new()
                    .trigger("Colour")
                    .trigger_content(well.stable_id())
                    .compact_trigger(true)
                    .trigger_style(over),
            )
            .unwrap();
        context.append_child(popover, well).unwrap();
        let style = context.world().node_style(popover.stable_id()).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::Selected));
        assert_eq!(style.control_height_step(), None, "still fitted");
        assert_eq!(style.control_padding_x_step(), None, "still fitted");
        assert_eq!(
            style.interaction.hovered.background,
            Some(SemanticColorRole::Hover)
        );
    }

    #[test]
    fn a_layout_overlay_writes_only_the_fields_it_sets() {
        let mut base = NodeStyle::default();
        {
            let layout = base.layout_mut();
            layout.width = Some(LengthSpec::Px(80.0));
            layout.min_width = Some(LengthSpec::Percent(50.0));
            layout.align_items = nana_ui_core::AlignSpec::Center;
            layout.paint.border_radii = Some([LengthSpec::Px(3.0); 4]);
        }
        let mut over = NodeStyle::default();
        {
            let layout = over.layout_mut();
            layout.min_width = Some(LengthSpec::Px(40.0));
            layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
            layout.paint.border_radii = Some([LengthSpec::Px(6.0); 4]);
        }
        let style = base.clone().overlaid(&over);
        let layout = style.layout.as_ref();
        assert_eq!(layout.width, Some(LengthSpec::Px(80.0)));
        assert_eq!(
            layout.min_width,
            Some(LengthSpec::Px(40.0)),
            "another variant, whole"
        );
        assert_eq!(layout.align_items, nana_ui_core::AlignSpec::Center);
        assert_eq!(layout.overflow_x, nana_ui_core::OverflowSpec::Hidden);
        assert_eq!(layout.paint.border_radii, Some([LengthSpec::Px(6.0); 4]));
        // An empty overlay is the base.
        assert_eq!(base.clone().overlaid(&NodeStyle::default()), base);
    }

    #[test]
    fn popover_hover_intent_opens_bridges_gap_closes_on_leave_and_respects_suppression_and_click() {
        use std::time::Duration;
        let doc = crate::DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let trigger_label = cx
            .create_detached_component(doc, crate::Text::new("Tools"))
            .unwrap();
        let popover = cx
            .create_component(
                doc,
                Popover::new()
                    .trigger("Tools")
                    .trigger_content(trigger_label.stable_id())
                    .placement(PopoverPlacement::Top)
                    .alignment(PopoverAlignment::End)
                    .hover_open_delay(Some(Duration::from_millis(250)))
                    .hover_close_delay(Duration::from_millis(220)),
            )
            .unwrap();
        let item = cx
            .create_component(doc, crate::Button::new("Scene"))
            .unwrap();
        cx.append_child(popover, trigger_label).unwrap();
        cx.append_child(popover, item).unwrap();
        // Position trigger near the bottom-right so `Placement::Top` hangs cleanly above it.
        cx.update_component(popover, |p, _| {
            let mut style = NodeStyle::default();
            let layout = style.layout_mut();
            layout.position = PositionSpec::Absolute;
            layout.offset_right = Some(LengthSpec::Px(40.0));
            layout.offset_bottom = Some(LengthSpec::Px(40.0));
            p.trigger_style = Some(style);
        })
        .unwrap();
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();

        // 1. Hover opens after 250ms dwell, not before.
        cx.set_pointer_hover_at(doc, 1, Some(popover.stable_id()), Duration::from_millis(0))
            .unwrap();
        cx.advance_animations(Duration::from_millis(200));
        assert!(!cx.read(popover, |p| p.open).unwrap());
        cx.advance_animations(Duration::from_millis(250));
        assert!(cx.read(popover, |p| p.open).unwrap());

        // 2. Moving pointer across the gap between trigger and surface keeps it open.
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(doc);
        let trig = cx
            .world()
            .canonical_layout_box(popover.stable_id())
            .unwrap();
        let content = cx.world().canonical_layout_box(item.stable_id()).unwrap();
        let gap_x = trig.x + trig.width * 0.5;
        let gap_y = (content.y + content.height + trig.y) * 0.5;
        let gap_hit = cx.pointer_target(doc, gap_x, gap_y);
        cx.set_pointer_hover_at(doc, 1, gap_hit, Duration::from_millis(300))
            .unwrap();
        cx.advance_animations(Duration::from_millis(600));
        assert!(
            cx.read(popover, |p| p.open).unwrap(),
            "hover popover must stay open while crossing gap ({gap_x},{gap_y}) hit={gap_hit:?}"
        );

        // 3. Leaving both trigger and surface closes after 220ms grace.
        cx.set_pointer_hover_at(doc, 1, None, Duration::from_millis(650))
            .unwrap();
        cx.advance_animations(Duration::from_millis(800));
        assert!(cx.read(popover, |p| p.open).unwrap());
        cx.advance_animations(Duration::from_millis(870));
        assert!(!cx.read(popover, |p| p.open).unwrap());

        // 4. Suppression blocks hover-open, while click-toggle still opens and stays open on leave.
        cx.update_component(popover, |p, _| p.hover_suppressed = true)
            .unwrap();
        cx.set_pointer_hover_at(
            doc,
            1,
            Some(popover.stable_id()),
            Duration::from_millis(900),
        )
        .unwrap();
        cx.advance_animations(Duration::from_millis(1300));
        assert!(!cx.read(popover, |p| p.open).unwrap());

        cx.toggle_popover(popover).unwrap();
        assert!(cx.read(popover, |p| p.open).unwrap());
        cx.set_pointer_hover_at(doc, 1, None, Duration::from_millis(1350))
            .unwrap();
        cx.advance_animations(Duration::from_millis(1700));
        assert!(
            cx.read(popover, |p| p.open).unwrap(),
            "click-opened popover must not auto-close on pointer leave"
        );

        // 5. Escape dismisses the open popover cleanly.
        assert!(cx.dismiss_popovers_on_escape().unwrap());
        assert!(!cx.read(popover, |p| p.open).unwrap());
    }

    #[test]
    fn popover_hover_rearms_after_suppression_clears_and_bridges_non_hittable_toolbar_child() {
        use std::time::Duration;
        let doc = crate::DocumentId::new(2).unwrap();
        let mut cx = AppContext::new();
        let trigger_label = cx
            .create_detached_component(doc, crate::Text::new("Tools"))
            .unwrap();
        let popover = cx
            .create_component(
                doc,
                Popover::new()
                    .trigger("Tools")
                    .trigger_content(trigger_label.stable_id())
                    .placement(PopoverPlacement::Top)
                    .alignment(PopoverAlignment::End)
                    .hover_open_delay(Some(Duration::from_millis(250)))
                    .hover_close_delay(Duration::from_millis(220))
                    .hover_suppressed(true),
            )
            .unwrap();
        // `Toolbar::new().chrome(false)` mirrors `MainDock`: it has `interaction.pointer_events = false`,
        // yet it is the first overlay child so `overlay_connector_hit` must still attach the hover bridge.
        let toolbar = cx
            .create_component(doc, crate::Toolbar::new().chrome(false))
            .unwrap();
        let item = cx
            .create_component(doc, crate::Button::new("Scene"))
            .unwrap();
        cx.append_child(popover, trigger_label).unwrap();
        cx.append_child(popover, toolbar).unwrap();
        cx.append_child(toolbar, item).unwrap();
        cx.update_component(popover, |p, _| {
            let mut style = NodeStyle::default();
            let layout = style.layout_mut();
            layout.position = PositionSpec::Absolute;
            layout.offset_right = Some(LengthSpec::Px(40.0));
            layout.offset_bottom = Some(LengthSpec::Px(40.0));
            p.trigger_style = Some(style);
        })
        .unwrap();
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();

        // 1. Pointer arrives while `hover_suppressed` is still true -> stays closed after 250ms.
        cx.set_pointer_hover_at(doc, 1, Some(popover.stable_id()), Duration::from_millis(0))
            .unwrap();
        cx.advance_animations(Duration::from_millis(260));
        assert!(!cx.read(popover, |p| p.open).unwrap());

        // 2. Suppression clears while pointer stays stationary on trigger -> `settle_popover`
        //    re-arms hover-open timer at current clock (260ms), opening after +250ms (510ms).
        cx.update_component(popover, |p, _| p.hover_suppressed = false)
            .unwrap();
        cx.advance_animations(Duration::from_millis(480));
        assert!(!cx.read(popover, |p| p.open).unwrap());
        cx.advance_animations(Duration::from_millis(520));
        assert!(
            cx.read(popover, |p| p.open).unwrap(),
            "hover-intent popover must open once suppression clears even without moving pointer"
        );

        // 3. Moving into the gap between trigger and non-hittable `Toolbar` child keeps it open.
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(doc);
        let trig = cx
            .world()
            .canonical_layout_box(popover.stable_id())
            .unwrap();
        let bar_box = cx
            .world()
            .canonical_layout_box(toolbar.stable_id())
            .unwrap();
        let gap_x = trig.x + trig.width * 0.5;
        let gap_y = (bar_box.y + bar_box.height + trig.y) * 0.5;
        let gap_hit = cx.pointer_target(doc, gap_x, gap_y);
        assert!(
            gap_hit.is_some(),
            "gap between trigger and Toolbar must still resolve a hover bridge hit ({gap_x},{gap_y})"
        );
        cx.set_pointer_hover_at(doc, 1, gap_hit, Duration::from_millis(550))
            .unwrap();
        cx.advance_animations(Duration::from_millis(900));
        assert!(
            cx.read(popover, |p| p.open).unwrap(),
            "hover bridge must keep Toolbar popover open across gap"
        );

        // 4. Leaving closes the popover; while the exit animation runs (`surface_closing`),
        //    the in-flow trigger remains interactive while exiting overlay items block input.
        cx.set_pointer_hover_at(doc, 1, None, Duration::from_millis(920))
            .unwrap();
        cx.advance_animations(Duration::from_millis(1160));
        assert!(!cx.read(popover, |p| p.open).unwrap());
        assert!(cx.world().surface_closing(popover.stable_id()));
        assert!(!cx.world().motion_blocks_input(popover.stable_id()));
        assert!(!cx.world().motion_blocks_input(trigger_label.stable_id()));
        assert!(cx.world().motion_blocks_input(item.stable_id()));
    }

    #[test]
    fn popover_hover_submenu_toggle_on_activate_false_emits_activate_and_closes_without_rearming() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use std::time::Duration;

        let doc = crate::DocumentId::new(3).unwrap();
        let mut cx = AppContext::new();
        let row = cx
            .create_component(
                doc,
                crate::Stack::row(12.0).with_layout(|l| {
                    l.position = PositionSpec::Absolute;
                    l.offset_left = Some(LengthSpec::Px(40.0));
                    l.offset_bottom = Some(LengthSpec::Px(40.0));
                }),
            )
            .unwrap();
        let clicks = Arc::new(AtomicUsize::new(0));
        let clicks_cb = Arc::clone(&clicks);
        let p1 = cx
            .create_detached_component(
                doc,
                Popover::new()
                    .trigger("Model")
                    .placement(PopoverPlacement::Top)
                    .hover_open_delay(Some(Duration::from_millis(250)))
                    .hover_close_delay(Duration::from_millis(220))
                    .toggle_on_activate(false),
            )
            .unwrap();
        let _ = cx.on(p1, move |_, _: &crate::Activate, _| {
            clicks_cb.fetch_add(1, Ordering::Relaxed);
        });
        let p1_item = cx
            .create_detached_component(doc, crate::Button::new("Widget"))
            .unwrap();
        cx.append_child(p1, p1_item).unwrap();

        let p2 = cx
            .create_detached_component(
                doc,
                Popover::new()
                    .trigger("Keys")
                    .placement(PopoverPlacement::Top)
                    .hover_open_delay(Some(Duration::from_millis(250)))
                    .hover_close_delay(Duration::from_millis(220))
                    .toggle_on_activate(false),
            )
            .unwrap();
        let p2_item = cx
            .create_detached_component(doc, crate::Button::new("Trigger"))
            .unwrap();
        cx.append_child(p2, p2_item).unwrap();

        cx.append_child(row, p1).unwrap();
        cx.append_child(row, p2).unwrap();
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(doc);

        let b1 = cx.world().canonical_layout_box(p1.stable_id()).unwrap();
        let b2 = cx.world().canonical_layout_box(p2.stable_id()).unwrap();
        let mut input = crate::HeadlessInput::bind(&mut cx, doc);
        let mut t = Duration::ZERO;

        // 1. Hover p1 -> opens after 250ms.
        input
            .pointer(
                &mut cx,
                nana_ui_input::PointerPhase::Move,
                b1.x + b1.width * 0.5,
                b1.y + b1.height * 0.5,
            )
            .unwrap();
        t += Duration::from_millis(260);
        input.set_now(t);
        cx.advance_animations(t);
        assert!(cx.read(p1, |p| p.open).unwrap());

        // 2. Click p1 trigger -> closes p1, fires Activate, and does NOT re-arm 260ms later.
        t += Duration::from_millis(20);
        input.set_now(t);
        input
            .pointer(
                &mut cx,
                nana_ui_input::PointerPhase::Down,
                b1.x + b1.width * 0.5,
                b1.y + b1.height * 0.5,
            )
            .unwrap();
        t += Duration::from_millis(20);
        input.set_now(t);
        input
            .pointer(
                &mut cx,
                nana_ui_input::PointerPhase::Up,
                b1.x + b1.width * 0.5,
                b1.y + b1.height * 0.5,
            )
            .unwrap();
        assert_eq!(clicks.load(Ordering::Relaxed), 1);
        assert!(!cx.read(p1, |p| p.open).unwrap());

        t += Duration::from_millis(280);
        input.set_now(t);
        cx.advance_animations(t);
        assert!(
            !cx.read(p1, |p| p.open).unwrap(),
            "clicking toggle_on_activate(false) hover submenu must not immediately re-open while pointer stays"
        );

        // 3. Re-enter via p2 after letting p1 open again -> hovering p2 closes p1 and opens p2.
        t += Duration::from_millis(300);
        input.set_now(t);
        cx.advance_animations(t);
        input
            .pointer(
                &mut cx,
                nana_ui_input::PointerPhase::Move,
                b2.x + b2.width * 0.5,
                b2.y + b2.height * 0.5,
            )
            .unwrap();
        t += Duration::from_millis(260);
        input.set_now(t);
        cx.advance_animations(t);
        assert!(cx.read(p2, |p| p.open).unwrap());

        input
            .pointer(
                &mut cx,
                nana_ui_input::PointerPhase::Move,
                b1.x + b1.width * 0.5,
                b1.y + b1.height * 0.5,
            )
            .unwrap();
        assert!(
            !cx.read(p2, |p| p.open).unwrap(),
            "entering another hover-enabled Popover must immediately close prior hover-opened one"
        );
        t += Duration::from_millis(260);
        input.set_now(t);
        cx.advance_animations(t);
        assert!(cx.read(p1, |p| p.open).unwrap());
    }

    #[test]
    fn popover_bare_surface_omits_outer_quad_while_keeping_items_and_hover_bridge() {
        let doc = crate::DocumentId::new(4).unwrap();
        let mut cx = AppContext::new();
        let root = cx
            .create_component(doc, crate::Stack::fill_column(0.0))
            .unwrap();
        let mut tstyle = NodeStyle::default();
        tstyle.layout_mut().position = PositionSpec::Absolute;
        tstyle.layout_mut().offset_left = Some(LengthSpec::Px(40.0));
        tstyle.layout_mut().offset_top = Some(LengthSpec::Px(500.0));
        let pop = cx
            .create_detached_component(
                doc,
                Popover::new()
                    .trigger("Model")
                    .placement(PopoverPlacement::Top)
                    .padding(0.0)
                    .bare_surface(true)
                    .trigger_style(tstyle)
                    .hover_open_delay(Some(std::time::Duration::from_millis(250)))
                    .open(true),
            )
            .unwrap();
        let item = cx
            .create_detached_component(doc, crate::Button::new("Widget"))
            .unwrap();
        cx.append_child(pop, item).unwrap();
        cx.append_child(root, pop).unwrap();
        cx.layout_document(doc, crate::LayoutViewport::new(800.0, 600.0))
            .unwrap();
        cx.rebuild_hit_test(doc);

        let visual = cx
            .world()
            .widget_visual_as::<MenuSurfaceVisual>(pop.stable_id())
            .expect("popover MenuSurfaceVisual");
        let theme = cx.world().node_theme(pop.stable_id());
        let bounds = cx.world().layout_box(pop.stable_id()).unwrap();
        let style = cx.world().computed_style(pop.stable_id()).unwrap();
        let source_style = cx.world().node_style(pop.stable_id()).unwrap();
        let output = visual.paint(&crate::WidgetPaintCtx {
            id: pop.stable_id(),
            world: cx.world(),
            bounds,
            content: bounds,
            style,
            source_style,
            style_model: theme.style_model(),
            theme,
            chrome_radii: nana_ui_core::ChromeRadii::default(),
        });
        assert!(
            !output
                .ops
                .iter()
                .any(|op| op.slot == crate::TRIGGERED_OVERLAY_SURFACE_SLOT),
            "bare_surface Popover must omit outer TRIGGERED_OVERLAY_SURFACE_SLOT quad: {:?}",
            output.ops
        );
        let item_box = cx.world().canonical_layout_box(item.stable_id()).unwrap();
        assert!(item_box.width > 1.0 && item_box.height > 1.0);
        assert!(
            item_box.y + item_box.height <= bounds.y,
            "child item must still be anchored above trigger: item={item_box:?} trigger={bounds:?}"
        );
    }

    #[test]
    fn popover_viewport_inset_keeps_clamped_surface_off_edges_and_preserves_unclamped_alignment() {
        use crate::{LayoutViewport, Stack};

        let mut cx = AppContext::new();
        let doc = crate::DocumentId::new(1).unwrap();
        let root = cx
            .create_component(
                doc,
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill),
            )
            .unwrap();

        let spacer = cx
            .create_component(doc, Stack::row(0.0).width(LengthSpec::Px(360.0)))
            .unwrap();
        let pop_edge = cx
            .create_detached_component(
                doc,
                Popover::new()
                    .trigger("Edge")
                    .open(true)
                    .placement(PopoverPlacement::Bottom)
                    .alignment(PopoverAlignment::Start)
                    .width(200.0)
                    .gap(6.0)
                    .padding(1.0)
                    .viewport_inset(8.0),
            )
            .unwrap();
        let edge_item = cx
            .create_detached_component(
                doc,
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Px(40.0)),
            )
            .unwrap();
        cx.append_child(pop_edge, edge_item).unwrap();
        cx.append_child(root, spacer).unwrap();
        cx.append_child(root, pop_edge).unwrap();
        cx.layout_document(doc, LayoutViewport::new(400.0, 300.0))
            .unwrap();

        let edge_surface =
            hanging_surface(cx.world(), pop_edge.stable_id()).expect("clamped surface bounds");
        assert!(edge_surface.x >= 8.0, "edge surface x={edge_surface:?}");
        assert!(
            edge_surface.x + edge_surface.width <= 400.0 - 8.0 + 0.01,
            "clamped surface must keep 8px right margin: {edge_surface:?}"
        );

        let mut cx2 = AppContext::new();
        let doc2 = crate::DocumentId::new(2).unwrap();
        let root2 = cx2
            .create_component(
                doc2,
                Stack::row(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Fill),
            )
            .unwrap();
        let lead = cx2
            .create_component(doc2, Stack::row(0.0).width(LengthSpec::Px(60.0)))
            .unwrap();
        let pop_mid = cx2
            .create_detached_component(
                doc2,
                Popover::new()
                    .trigger("Mid")
                    .open(true)
                    .placement(PopoverPlacement::Bottom)
                    .alignment(PopoverAlignment::Start)
                    .width(180.0)
                    .gap(6.0)
                    .padding(1.0)
                    .viewport_inset(8.0),
            )
            .unwrap();
        let mid_item = cx2
            .create_detached_component(
                doc2,
                Stack::column(0.0)
                    .width(LengthSpec::Fill)
                    .height(LengthSpec::Px(40.0)),
            )
            .unwrap();
        cx2.append_child(pop_mid, mid_item).unwrap();
        cx2.append_child(root2, lead).unwrap();
        cx2.append_child(root2, pop_mid).unwrap();
        cx2.layout_document(doc2, LayoutViewport::new(500.0, 300.0))
            .unwrap();

        let trig_box = cx2
            .world()
            .canonical_layout_box(pop_mid.stable_id())
            .unwrap();
        let mid_surface =
            hanging_surface(cx2.world(), pop_mid.stable_id()).expect("mid surface bounds");
        assert!(
            (mid_surface.x - trig_box.x).abs() <= 0.01,
            "unclamped popover must align with trigger x: surface={mid_surface:?} trig={trig_box:?}"
        );
        assert!(
            (mid_surface.y - (trig_box.y + trig_box.height + 6.0)).abs() <= 0.01,
            "unclamped popover must preserve exact gap below trigger: surface={mid_surface:?} trig={trig_box:?}"
        );
    }

    #[test]
    fn picker_trigger_places_leading_label_and_trailing_chevron_inside_bounds() {
        let mut context = AppContext::new();
        let root = context
            .create_component(document(), crate::Stack::row(8.0))
            .unwrap();
        let with_icon = context
            .create_detached_component(
                document(),
                ActionMenu::new().picker_trigger(Some(Icons::Search), "Claude Sonnet"),
            )
            .unwrap();
        let without_icon = context
            .create_detached_component(document(), ActionMenu::new().picker_trigger(None, "默认"))
            .unwrap();
        context.append_child(root, with_icon).unwrap();
        context.append_child(root, without_icon).unwrap();
        context
            .layout_document(document(), LayoutViewport::new(400.0, 200.0))
            .unwrap();

        let trig_a = context
            .world()
            .canonical_layout_box(with_icon.stable_id())
            .unwrap();
        let geom_a = context
            .world()
            .menu_surface_geometry(with_icon.stable_id())
            .expect("with_icon geometry");
        let (_, lead_a) = geom_a.trigger_icon.expect("leading icon");
        let label_a = geom_a.trigger.expect("label");
        let (trail_icon_a, trail_a) = geom_a.trigger_trailing_icon.expect("trailing icon");
        assert_eq!(trail_icon_a, Icons::ChevronDown);
        assert!(lead_a.x >= trig_a.x);
        assert!(lead_a.x + lead_a.width < label_a.bounds.x);
        assert!(label_a.bounds.x + label_a.bounds.width < trail_a.x);
        assert!(trail_a.x + trail_a.width <= trig_a.x + trig_a.width + 0.5);

        let trig_b = context
            .world()
            .canonical_layout_box(without_icon.stable_id())
            .unwrap();
        let geom_b = context
            .world()
            .menu_surface_geometry(without_icon.stable_id())
            .expect("without_icon geometry");
        assert!(geom_b.trigger_icon.is_none());
        let label_b = geom_b.trigger.expect("label_b");
        let (_, trail_b) = geom_b.trigger_trailing_icon.expect("trailing_b");
        assert!(label_b.bounds.x >= trig_b.x);
        assert!(label_b.bounds.x + label_b.bounds.width < trail_b.x);
        assert!(trail_b.x + trail_b.width <= trig_b.x + trig_b.width + 0.5);
    }

    #[test]
    fn hover_popover_flick_velocity_suppresses_fast_flick_and_opens_after_settling() {
        settle_after_a_flick(100);
    }

    #[test]
    fn a_hover_popover_without_a_delay_opens_as_the_pointer_settles() {
        settle_after_a_flick(0);
    }

    fn settle_after_a_flick(open_delay_ms: u64) {
        let mut cx = AppContext::new();
        let popover = cx
            .create_component(
                document(),
                Popover::new()
                    .trigger("Info")
                    .hover_open_delay(Some(std::time::Duration::from_millis(open_delay_ms)))
                    .hover_flick_velocity(Some(500.0)),
            )
            .unwrap();
        let id = popover.stable_id();

        // Fast move: (0, 0) at 0ms -> (200, 0) at 50ms = 4000 px/s (> 500 px/s).
        cx.set_pointer_hover_at(document(), 1, None, std::time::Duration::ZERO)
            .unwrap();
        cx.set_pointer_location(document(), 1, Some((0.0, 0.0)));
        cx.set_pointer_hover_at(document(), 1, None, std::time::Duration::from_millis(50))
            .unwrap();
        cx.set_pointer_location(document(), 1, Some((200.0, 0.0)));
        cx.set_pointer_hover_at(
            document(),
            1,
            Some(id),
            std::time::Duration::from_millis(50),
        )
        .unwrap();

        cx.advance_animations(std::time::Duration::from_millis(200));
        assert!(!cx.read(popover, |p| p.open).unwrap());

        // Slow settle on trigger: (200, 0) -> (202, 0) over 200ms = 10 px/s (<= 500 px/s).
        cx.set_pointer_hover_at(
            document(),
            1,
            Some(id),
            std::time::Duration::from_millis(250),
        )
        .unwrap();
        cx.set_pointer_location(document(), 1, Some((202.0, 0.0)));
        cx.set_pointer_hover_at(
            document(),
            1,
            Some(id),
            std::time::Duration::from_millis(250),
        )
        .unwrap();

        assert_eq!(cx.read(popover, |p| p.open).unwrap(), open_delay_ms == 0);
        cx.advance_animations(std::time::Duration::from_millis(360));
        assert!(cx.read(popover, |p| p.open).unwrap());
    }

    /// A trigger scrolled out of the window leaves its capped surface at the
    /// nearest edge, whole, on whichever side it went.
    #[test]
    fn a_capped_surface_stays_in_the_room_when_its_anchor_left_it() {
        let room = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 960.0,
            height: 600.0,
        };
        for (anchor_y, expected_y) in [(900.0, 400.0), (-300.0, 0.0)] {
            for placement in [PopoverPlacement::Bottom, PopoverPlacement::Top] {
                let anchor = LayoutBox {
                    x: 100.0,
                    y: anchor_y,
                    width: 80.0,
                    height: 24.0,
                };
                let surface = resolve_anchored_surface(
                    anchor,
                    240.0,
                    200.0,
                    room,
                    placement,
                    PopoverAlignment::Start,
                    4.0,
                    AnchorOverflow::Cap,
                );
                assert_eq!((surface.y, surface.height), (expected_y, 200.0));
                let tall = resolve_anchored_surface(
                    anchor,
                    240.0,
                    2_000.0,
                    room,
                    placement,
                    PopoverAlignment::Start,
                    4.0,
                    AnchorOverflow::Cap,
                );
                assert_eq!((tall.y, tall.height), (0.0, 600.0));
            }
        }
    }
}
