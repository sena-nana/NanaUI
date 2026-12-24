//! Declarative component recipes for high-frequency controls (#341).
//!
//! Each recipe moves role, metric-step, width, weight, alpha and elevation
//! decisions out of runtime component bodies and into the compiled theme so
//! custom themes and `ThemeScope` overlays drive them without hardcoding.

use serde::{Deserialize, Serialize};

use super::RadiusTier;
use super::tokens::{ElevationRole, SpacingStep, TextWeight, TypographyTokens};
use crate::style_model::{SemanticColorMix, SemanticColorRole};

recipe_part! {
    /// What a bordered field looks like at rest and in each state: text
    /// inputs and select triggers are the same box, and state it once each
    /// through this.
    ///
    /// The states stack the way a field's do: `invalid_border` replaces the
    /// resting, hovered and focused edge alike, and the three `disabled_*`
    /// roles replace everything.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct FieldChrome, draft FieldChromeDraft {
        pub background: SemanticColorRole,
        pub foreground: SemanticColorRole,
        /// The text shown while the field holds no value.
        pub placeholder: SemanticColorRole,
        pub border: SemanticColorRole,
        pub hover_border: SemanticColorRole,
        pub focus_border: SemanticColorRole,
        /// The fill a focused field takes, mixed over its background.
        pub focus_background_mix: SemanticColorMix,
        pub disabled_foreground: SemanticColorRole,
        pub disabled_background: SemanticColorRole,
        pub disabled_border: SemanticColorRole,
        pub invalid_border: SemanticColorRole,
    }
}

impl FieldChrome {
    pub const DEFAULT: Self = Self {
        background: SemanticColorRole::Background,
        foreground: SemanticColorRole::Text,
        placeholder: SemanticColorRole::Faint,
        border: SemanticColorRole::Border,
        hover_border: SemanticColorRole::BorderStrong,
        focus_border: SemanticColorRole::BorderStrong,
        focus_background_mix: SemanticColorMix::new(
            SemanticColorRole::Background,
            SemanticColorRole::Text,
            0.95,
        ),
        disabled_foreground: SemanticColorRole::Faint,
        disabled_background: SemanticColorRole::Subtle,
        disabled_border: SemanticColorRole::Border,
        invalid_border: SemanticColorRole::Danger,
    };
}

impl Default for FieldChrome {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How a control shows keyboard focus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum FocusMark {
    /// Its own fill, text or edge changes to the focused colours.
    #[default]
    Paint,
    /// It keeps its colours and the theme's focus ring
    /// ([`super::ThemeMetrics::focus_ring`]) goes around it. For a control
    /// whose fill already says something, such as "selected" or "on".
    Ring,
}

recipe! {
    /// Recipe for single- and multi-line input controls (`TextInput`, `NumberInput`, `TextArea`).
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct InputRecipe, draft InputRecipeDraft, slot input(RECIPE_INPUT) {
        parts {
            /// The box: fill, text, edge and their states.
            pub field: FieldChrome => FieldChromeDraft,
        }
        pub invalid_focus_border_width: f32,
        pub selection_background: SemanticColorRole,
        pub preedit_underline: SemanticColorRole,
        pub multiline_height_factor: f32,
        pub multiline_line_height: f32,
        pub additional_caret_alpha: f32,
    }
}

impl InputRecipe {
    pub const DEFAULT: Self = Self {
        field: FieldChrome::DEFAULT,
        invalid_focus_border_width: 2.0,
        selection_background: SemanticColorRole::AccentSoft,
        preedit_underline: SemanticColorRole::Accent,
        multiline_height_factor: 3.0,
        multiline_line_height: 1.45,
        additional_caret_alpha: 0.55,
    };

    pub(super) const fn lengths(&self) -> [(&'static str, f32); 1] {
        [(
            "input.invalid_focus_border_width",
            self.invalid_focus_border_width,
        )]
    }
}

impl Default for InputRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for `Select`, `Dropdown`, and `SearchDropdown`.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SelectRecipe, draft SelectRecipeDraft, slot select(RECIPE_SELECT) {
        parts {
            /// The trigger's box: fill, text, edge and their states.
            pub field: FieldChrome => FieldChromeDraft,
        }
        /// The trigger's fill while it cannot be opened.
        pub inactive_background: SemanticColorRole,
        pub hint: SemanticColorRole,
        pub handle: SemanticColorRole,
        /// The trigger's edge while its list is open.
        pub open_border: SemanticColorRole,
        /// The focused edge of `Select` itself; `Dropdown` and
        /// `SearchDropdown` take the field's.
        pub select_focus_border: SemanticColorRole,
        pub invalid_open_border_width: f32,
        pub bare_open_background: SemanticColorRole,
        pub bare_hover_background: SemanticColorRole,
        pub bare_pressed_background: SemanticColorRole,
        pub menu_selected_background: SemanticColorRole,
        /// Whether the trigger draws its edge. Without one the fill alone is
        /// the box; an invalid trigger still draws its edge, and system high
        /// contrast draws `field.border` around it.
        pub bordered: bool,
        /// The fill under the pointer, `None` for the resting one.
        pub hover_background: Option<SemanticColorMix>,
        /// A rule between the value and the arrow, from edge to edge: the
        /// arrow then stands centred in a cell of its own.
        pub handle_divider: Option<SemanticColorMix>,
        /// How the trigger shows keyboard focus.
        pub focus: FocusMark,
        pub menu_elevation: ElevationRole,
        pub checkmark_width: f32,
        pub checkmark_weight: u16,
    }
}

impl SelectRecipe {
    pub const DEFAULT: Self = Self {
        field: FieldChrome::DEFAULT,
        inactive_background: SemanticColorRole::Subtle,
        hint: SemanticColorRole::Muted,
        handle: SemanticColorRole::Muted,
        open_border: SemanticColorRole::BorderSoft,
        select_focus_border: SemanticColorRole::BorderStrong,
        invalid_open_border_width: 2.0,
        bare_open_background: SemanticColorRole::Hover,
        bare_hover_background: SemanticColorRole::Hover,
        bare_pressed_background: SemanticColorRole::Active,
        menu_selected_background: SemanticColorRole::Selected,
        bordered: true,
        hover_background: None,
        handle_divider: None,
        focus: FocusMark::Paint,
        menu_elevation: ElevationRole::Dropdown,
        checkmark_width: 16.0,
        checkmark_weight: TypographyTokens::DEFAULT.bold,
    };

    pub(super) const fn lengths(&self) -> [(&'static str, f32); 2] {
        [
            (
                "select.invalid_open_border_width",
                self.invalid_open_border_width,
            ),
            ("select.checkmark_width", self.checkmark_width),
        ]
    }
}

impl Default for SelectRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for `Tabs` strips and tab options.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TabsRecipe, draft TabsRecipeDraft, slot tabs(RECIPE_TABS) {
        pub strip_gap: SpacingStep,
        pub option_padding_extra: SpacingStep,
        pub icon_gap: SpacingStep,
        pub font_weight: TextWeight,
        pub foreground: SemanticColorRole,
        pub hover_foreground: SemanticColorRole,
        pub selected_foreground: SemanticColorRole,
        pub disabled_foreground: SemanticColorRole,
        pub hover_background: SemanticColorRole,
        pub pressed_background: SemanticColorRole,
        pub selected_background: SemanticColorRole,
        pub selected_hover_background: SemanticColorRole,
        pub selected_pressed_background: SemanticColorRole,
        pub focus_surface: SemanticColorRole,
        pub focus_border: SemanticColorRole,
        pub focus_text: SemanticColorRole,
    }
}

impl TabsRecipe {
    pub const DEFAULT: Self = Self {
        strip_gap: SpacingStep::Xs,
        option_padding_extra: SpacingStep::Xxs,
        icon_gap: SpacingStep::Xs,
        font_weight: TextWeight::Medium,
        foreground: SemanticColorRole::Muted,
        hover_foreground: SemanticColorRole::Text,
        selected_foreground: SemanticColorRole::Text,
        disabled_foreground: SemanticColorRole::Faint,
        hover_background: SemanticColorRole::Hover,
        pressed_background: SemanticColorRole::Active,
        selected_background: SemanticColorRole::Selected,
        selected_hover_background: SemanticColorRole::SelectedHover,
        selected_pressed_background: SemanticColorRole::SelectedPressed,
        focus_surface: SemanticColorRole::FocusSurface,
        focus_border: SemanticColorRole::FocusBorder,
        focus_text: SemanticColorRole::FocusText,
    };
}

impl Default for TabsRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// How a `SegmentedControl`'s options sit in its track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SegmentedFit {
    /// Each option is a pill set in from the track's edge.
    #[default]
    Inset,
    /// The options are cells that fill the track: they meet at a hairline,
    /// follow the track's corners at its ends and are square between.
    Flush,
}

recipe! {
    /// Recipe for `SegmentedControl` tracks and their options.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SegmentedRecipe, draft SegmentedRecipeDraft, slot segmented(RECIPE_SEGMENTED) {
        pub fit: SegmentedFit,
        pub track_background: SemanticColorMix,
        /// The track's edge, `None` for a track its fill alone draws. System
        /// high contrast outlines a track without one, and its selected
        /// option.
        pub track_border: Option<SemanticColorRole>,
        pub divider: SemanticColorMix,
        /// The dividers' length as a share of the options' height.
        pub divider_extent: f32,
        /// Whether the selected option keeps the dividers on its two sides.
        pub divide_selected: bool,
        pub font_weight: TextWeight,
        pub selected_font_weight: TextWeight,
        pub foreground: SemanticColorRole,
        pub hover_foreground: SemanticColorRole,
        pub selected_foreground: SemanticColorRole,
        pub disabled_foreground: SemanticColorRole,
        pub hover_background: SemanticColorMix,
        pub pressed_background: SemanticColorMix,
        pub selected_background: SemanticColorMix,
        pub selected_hover_background: SemanticColorMix,
        pub selected_pressed_background: SemanticColorMix,
        pub focus: FocusMark,
    }
}

impl SegmentedRecipe {
    pub const DEFAULT: Self = Self {
        fit: SegmentedFit::Inset,
        track_background: SemanticColorMix::role(SemanticColorRole::Background),
        track_border: Some(SemanticColorRole::Border),
        divider: SemanticColorMix::role(SemanticColorRole::Border),
        divider_extent: 0.55,
        divide_selected: true,
        font_weight: TextWeight::Medium,
        selected_font_weight: TextWeight::Medium,
        foreground: SemanticColorRole::Muted,
        hover_foreground: SemanticColorRole::Text,
        selected_foreground: SemanticColorRole::Text,
        disabled_foreground: SemanticColorRole::Faint,
        hover_background: SemanticColorMix::role(SemanticColorRole::Hover),
        pressed_background: SemanticColorMix::role(SemanticColorRole::Active),
        selected_background: SemanticColorMix::role(SemanticColorRole::Selected),
        selected_hover_background: SemanticColorMix::role(SemanticColorRole::SelectedHover),
        selected_pressed_background: SemanticColorMix::role(SemanticColorRole::SelectedPressed),
        focus: FocusMark::Paint,
    };

    pub(super) const fn mixes(&self) -> [(&'static str, SemanticColorMix); 7] {
        [
            ("segmented.track_background", self.track_background),
            ("segmented.divider", self.divider),
            ("segmented.hover_background", self.hover_background),
            ("segmented.pressed_background", self.pressed_background),
            ("segmented.selected_background", self.selected_background),
            (
                "segmented.selected_hover_background",
                self.selected_hover_background,
            ),
            (
                "segmented.selected_pressed_background",
                self.selected_pressed_background,
            ),
        ]
    }
}

impl Default for SegmentedRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe_part! {
    /// What a `Switch` paints in one position, on or off.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SwitchPaint, draft SwitchPaintDraft {
        pub track: SemanticColorMix,
        pub hover_track: SemanticColorMix,
        pub pressed_track: SemanticColorMix,
        /// The track's edge, `None` for none. An invalid switch draws a
        /// danger edge either way, and system high contrast outlines a track
        /// without one.
        pub border: Option<SemanticColorMix>,
        pub hover_border: Option<SemanticColorMix>,
        pub pressed_border: Option<SemanticColorMix>,
        pub thumb: SemanticColorMix,
        pub hover_thumb: SemanticColorMix,
        pub pressed_thumb: SemanticColorMix,
    }
}

recipe! {
    /// Recipe for `Switch`. The track's size is [`super::SwitchMetrics`].
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct SwitchRecipe, draft SwitchRecipeDraft, slot switch(RECIPE_SWITCH) {
        parts {
            pub off: SwitchPaint => SwitchPaintDraft,
            pub on: SwitchPaint => SwitchPaintDraft,
        }
        /// The thumb's width over its height: `1` is a disc, more a capsule.
        pub thumb_aspect: f32,
        /// How strongly a disabled switch's track and thumb still show.
        pub disabled_opacity: f32,
    }
}

impl SwitchRecipe {
    pub const DEFAULT: Self = {
        use SemanticColorRole as Role;
        const TRACK: SemanticColorMix = SemanticColorMix::new(
            SemanticColorRole::Hover,
            SemanticColorRole::Background,
            0.78,
        );
        const OFF_THUMB: SemanticColorMix = SemanticColorMix::new(
            SemanticColorRole::Faint,
            SemanticColorRole::Background,
            0.70,
        );
        Self {
            off: SwitchPaint {
                track: TRACK,
                hover_track: TRACK,
                pressed_track: TRACK,
                border: Some(SemanticColorMix::role(Role::BorderStrong)),
                hover_border: Some(SemanticColorMix::new(
                    Role::Accent,
                    Role::BorderStrong,
                    0.42,
                )),
                pressed_border: Some(SemanticColorMix::new(
                    Role::Accent,
                    Role::BorderStrong,
                    0.70,
                )),
                thumb: OFF_THUMB,
                hover_thumb: OFF_THUMB,
                pressed_thumb: OFF_THUMB,
            },
            on: SwitchPaint {
                track: SemanticColorMix::role(Role::Accent),
                hover_track: SemanticColorMix::role(Role::Accent),
                pressed_track: SemanticColorMix::role(Role::AccentStrong),
                border: Some(SemanticColorMix::role(Role::Accent)),
                hover_border: Some(SemanticColorMix::role(Role::AccentStrong)),
                pressed_border: Some(SemanticColorMix::role(Role::AccentStrong)),
                thumb: SemanticColorMix::role(Role::AccentText),
                hover_thumb: SemanticColorMix::role(Role::AccentText),
                pressed_thumb: SemanticColorMix::role(Role::AccentText),
            },
            thumb_aspect: 1.0,
            disabled_opacity: 0.55,
        }
    };
}

impl Default for SwitchRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for the track of `RangeField`.
    ///
    /// A piece left `None` takes the field's own style: its background for
    /// the run before the thumb and the thumb itself, its border for the run
    /// after it. A piece stated here is painted in that colour whatever the
    /// field's own style says; only the thumb has colours for the pointer.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct RangeRecipe, draft RangeRecipeDraft, slot range(RECIPE_RANGE) {
        /// The run of the track before the thumb.
        pub filled: Option<SemanticColorMix>,
        /// The run of the track after the thumb.
        pub rest: Option<SemanticColorMix>,
        pub thumb: Option<SemanticColorMix>,
        /// The thumb while the pointer is over the field; `None` keeps it as
        /// it rests.
        pub hover_thumb: Option<SemanticColorMix>,
        /// The thumb while the field is held; `None` keeps the hovered one.
        pub pressed_thumb: Option<SemanticColorMix>,
        /// The value written on a value thumb.
        pub thumb_foreground: SemanticColorRole,
        /// A disabled field keeps its resting colours at this strength.
        /// `None` paints it in its style's disabled colours instead.
        pub disabled_opacity: Option<f32>,
    }
}

impl RangeRecipe {
    pub const DEFAULT: Self = Self {
        filled: None,
        rest: None,
        thumb: None,
        hover_thumb: None,
        pressed_thumb: None,
        thumb_foreground: SemanticColorRole::AccentText,
        disabled_opacity: None,
    };
}

impl Default for RangeRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for `Progress` bars.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct ProgressRecipe, draft ProgressRecipeDraft, slot progress(RECIPE_PROGRESS) {
        /// The space between the fill and what is left of the track. `0`
        /// lays the fill over a whole track.
        pub gap: f32,
    }
}

impl ProgressRecipe {
    pub const DEFAULT: Self = Self { gap: 0.0 };
}

impl Default for ProgressRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for `TreeView` rows, icons, toggle indicators, and drag-drop marks.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct TreeViewRecipe, draft TreeViewRecipeDraft, slot tree_view(RECIPE_TREE_VIEW) {
        pub selected_background: SemanticColorRole,
        pub hover_background: Option<SemanticColorRole>,
        pub foreground: SemanticColorRole,
        pub disabled_foreground: SemanticColorRole,
        pub icon: SemanticColorRole,
        pub disabled_icon: SemanticColorRole,
        pub toggle_on: SemanticColorRole,
        pub toggle_off: SemanticColorRole,
        pub selected_weight: u16,
        pub drop_indicator: SemanticColorRole,
        pub drop_line_width: f32,
        pub drop_outline_width: f32,
    }
}

impl TreeViewRecipe {
    pub const DEFAULT: Self = Self {
        selected_background: SemanticColorRole::Selected,
        hover_background: None,
        foreground: SemanticColorRole::Text,
        disabled_foreground: SemanticColorRole::Faint,
        icon: SemanticColorRole::Muted,
        disabled_icon: SemanticColorRole::Faint,
        toggle_on: SemanticColorRole::Muted,
        toggle_off: SemanticColorRole::Faint,
        selected_weight: TypographyTokens::DEFAULT.semibold,
        drop_indicator: SemanticColorRole::Accent,
        drop_line_width: 2.0,
        drop_outline_width: 2.0,
    };

    pub(super) const fn lengths(&self) -> [(&'static str, f32); 2] {
        [
            ("tree_view.drop_line_width", self.drop_line_width),
            ("tree_view.drop_outline_width", self.drop_outline_width),
        ]
    }
}

impl Default for TreeViewRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}

recipe! {
    /// Recipe for `ActionMenu`, `ContextMenu`, `Popover` menus, and `AppMenuBar`.
    #[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
    #[serde(deny_unknown_fields)]
    pub struct MenuRecipe, draft MenuRecipeDraft, slot menu(RECIPE_MENU) {
        pub surface_background: SemanticColorRole,
        pub surface_border: SemanticColorRole,
        pub surface_radius: RadiusTier,
        pub surface_padding: SpacingStep,
        pub item_gap: SpacingStep,
        pub surface_elevation: ElevationRole,
        pub bar_elevation: ElevationRole,
        pub separator_color: SemanticColorRole,
        pub item_foreground: SemanticColorRole,
        pub item_danger_foreground: SemanticColorRole,
        pub item_disabled_foreground: SemanticColorRole,
        pub item_icon: SemanticColorRole,
        pub item_hint: SemanticColorRole,
        pub item_hover_background: SemanticColorRole,
        pub item_pressed_background: SemanticColorRole,
        pub item_danger_hover_background: SemanticColorRole,
        pub item_danger_pressed_background: SemanticColorRole,
        pub item_label_weight: TextWeight,
        pub bar_padding_x: SpacingStep,
        pub bar_title_padding_x: SpacingStep,
        pub mark_width: f32,
    }
}

impl MenuRecipe {
    pub const DEFAULT: Self = Self {
        surface_background: SemanticColorRole::Surface,
        surface_border: SemanticColorRole::BorderSoft,
        surface_radius: RadiusTier::Md,
        surface_padding: SpacingStep::Xs,
        item_gap: SpacingStep::Xxs,
        surface_elevation: ElevationRole::Menu,
        bar_elevation: ElevationRole::MenuBar,
        separator_color: SemanticColorRole::Border,
        item_foreground: SemanticColorRole::Text,
        item_danger_foreground: SemanticColorRole::Danger,
        item_disabled_foreground: SemanticColorRole::Faint,
        item_icon: SemanticColorRole::Muted,
        item_hint: SemanticColorRole::Muted,
        item_hover_background: SemanticColorRole::Hover,
        item_pressed_background: SemanticColorRole::Active,
        item_danger_hover_background: SemanticColorRole::AccentSoft,
        item_danger_pressed_background: SemanticColorRole::AccentSoftPressed,
        item_label_weight: TextWeight::Medium,
        bar_padding_x: SpacingStep::Xxs,
        bar_title_padding_x: SpacingStep::Sm,
        mark_width: 16.0,
    };

    pub(super) const fn lengths(&self) -> [(&'static str, f32); 1] {
        [("menu.mark_width", self.mark_width)]
    }
}

impl Default for MenuRecipe {
    fn default() -> Self {
        Self::DEFAULT
    }
}
