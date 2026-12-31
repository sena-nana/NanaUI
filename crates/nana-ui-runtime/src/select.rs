use std::sync::Arc;

use nana_ui_core::{ControlSize, LengthSpec, SemanticColorRole, SemanticPalette};

use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentElevation, ComponentImage,
    ComponentTextRegion, ComputedStyle, Entity, InteractionState, InteractionStyle, LayoutBox,
    ListboxState, MutationQueue, NodeKind, NodeStyle, SelectMenuGeometry, SelectMenuRoom,
    SelectMenuScroll, SelectOptionData, SemanticPaint, StableNodeId, TextContent,
    TextHorizontalAlignment, TextVerticalAlignment, TextureSlotName, UiWorld,
};

/// Width of the drop-down arrow at the end of the field.
#[cfg(test)]
pub(crate) const HANDLE_WIDTH: f32 = nana_ui_core::TypographyTokens::DEFAULT.line;
/// The menu surface's stroke, inside its box: the rows scroll within it.
const MENU_BORDER: f32 = nana_ui_core::HAIRLINE;
/// Between a label and its hint, in the field and in a menu row.
pub(crate) const HINT_GAP: f32 = nana_ui_core::space::MD;
/// Set on a row's index to name its tag's pill among the row backgrounds.
const HINT_FILL_INDEX: usize = 1 << 31;
/// Between an option's picture and its label, in the field and in a menu
/// row: the gap a menu row leaves after its icon.
pub(crate) const IMAGE_GAP: f32 = nana_ui_core::space::MD;

/// Edge of an option's round picture ([`SelectOption::image`]): the line box
/// of the select's text, as a menu row's picture
/// ([`crate::menus::row_image_size`]); this control's text sizes come from the
/// type scale rather than the installed theme.
pub(crate) const fn image_size(size: ControlSize) -> f32 {
    size.line_height()
}

/// Option identity stays application-owned. Disabled options remain visible.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOption {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub content: Option<Arc<crate::InlineContent>>,
    /// Quieter text that goes with the label — the original beside a
    /// translated name. See [`Self::hint`].
    pub hint: Option<Arc<str>>,
    /// A round host-texture picture in front of the label. See
    /// [`Self::image`].
    pub image: Option<TextureSlotName>,
    pub disabled: bool,
}

impl SelectOption {
    pub fn new(value: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            content: None,
            hint: None,
            image: None,
            disabled: false,
        }
    }

    /// Show the host texture `slot` as a round picture in front of the
    /// label, in the menu row and, while this option is the one shown, in
    /// the field, the way an [`crate::Avatar`] of that slot shows it. It
    /// takes the text's line box. An empty slot, or one the host has not
    /// registered, shows the placeholder circle and the label stays put.
    /// Decorative: the label names the option.
    pub fn image(mut self, slot: impl Into<TextureSlotName>) -> Self {
        self.image = Some(slot.into());
        self
    }

    /// Quieter text drawn after the label, in the menu row at its end and in
    /// the field after the label of the option it shows, and said after the
    /// label. It gives way first when the width runs out. An empty hint is
    /// none.
    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = hint.into();
        self.hint = (!hint.is_empty()).then_some(hint);
        self
    }

    /// Fill-colour spans over the label; see [`crate::SelectOptionData::content`].
    pub fn content(mut self, content: impl Into<crate::InlineContent>) -> Self {
        (self.label, self.content) = crate::select::option_content(content.into());
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

/// Committed selection from pointer, keyboard or accessibility.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectChanged {
    pub value: Arc<str>,
}

/// The menu opened or closed, however that happened: the field activated,
/// an option chosen, Escape, a press elsewhere, or a refresh that changed the
/// options or disabled the field. A write that leaves it as it was sends
/// nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectToggled {
    pub open: bool,
}

/// Single-value field. Disabled options stay visible in the opened menu.
#[derive(Debug, Clone, PartialEq)]
pub struct Select {
    pub value: Option<Arc<str>>,
    pub options: Vec<SelectOption>,
    /// What the field is for, said by assistive technology and never drawn
    /// (`aria-label`): a select shows its value, not its name. `None` leaves
    /// the name to whatever names the field (a settings row's label,
    /// [`crate::view::El::labelled_by`]), else to the option it shows.
    pub label: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    pub placeholder: Option<Arc<str>>,
    pub size: ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub invalid: bool,
    /// Whether the menu is open, where its highlight is and how it is
    /// scrolled. See [`ListboxState`].
    pub menu: ListboxState,
    /// Size the field's content to its widest option and its arrow, as a
    /// native `<select>` sizes itself, rather than to the label it shows.
    /// See [`Self::fit_options`].
    pub fit_options: bool,
    /// Visual mounting scope for the open dropdown menu (defaults to
    /// [`nana_ui_core::OverlayMount::NearestModal`]). The closed field
    /// remains inside its ancestor chain.
    pub overlay_mount: nana_ui_core::OverlayMount,
    pub style: NodeStyle,
}

impl Select {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn new(value: Option<impl Into<Arc<str>>>) -> Self {
        Self {
            value: value.map(Into::into),
            options: Vec::new(),
            label: None,
            accessible_description: None,
            placeholder: None,
            size: ControlSize::Medium,
            disabled: false,
            loading: false,
            invalid: false,
            menu: ListboxState::default(),
            fit_options: false,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            style: field_style_for_size(ControlSize::Medium),
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SelectOption>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    /// See [`Self::label`]; an empty name is none.
    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        let label = label.into();
        self.label = (!label.is_empty()).then_some(label);
        self
    }

    /// The spoken name (`aria-label`); the same field as [`Self::label`],
    /// which this control never draws. Independent of the placeholder. An
    /// empty name is none.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.label = (!name.is_empty()).then_some(name);
        self
    }

    /// See [`Self::accessible_description`](field@Self::accessible_description);
    /// an empty description is none.
    pub fn accessible_description(mut self, description: impl Into<Arc<str>>) -> Self {
        let description = description.into();
        self.accessible_description = (!description.is_empty()).then_some(description);
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        let placeholder = placeholder.into();
        self.placeholder = (!placeholder.is_empty()).then_some(placeholder);
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        apply_field_size(&mut self.style, size);
        self
    }

    /// Set where the open dropdown menu mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    /// Size the field like a native `<select>`: its content is as wide as its
    /// widest option (or, while it shows it, its placeholder) plus the arrow,
    /// whichever option it shows, so choosing another one does not move it.
    ///
    /// This is the field's own content width, which a content-sized width
    /// (`LengthSpec::Shrink`, CSS `max-content`) uses. The default width
    /// still fills the row, and an explicit width, `min_width` or `max_width`
    /// still applies over it.
    pub fn fit_options(mut self, fit: bool) -> Self {
        self.fit_options = fit;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn opened(mut self, opened: bool) -> Self {
        let highlighted = self.selected_index().or_else(|| self.first_enabled());
        self.menu.set_opened(opened, || highlighted);
        self
    }

    pub fn inactive(&self) -> bool {
        self.disabled || self.loading
    }

    /// Whether the menu is shown: open, and the field not disabled or loading.
    fn menu_open(&self) -> bool {
        self.menu.opened && !self.inactive()
    }

    pub fn selected_index(&self) -> Option<usize> {
        let value = self.value.as_ref()?;
        self.options
            .iter()
            .position(|option| &option.value == value)
    }

    pub fn display_label(&self) -> (Arc<str>, bool) {
        if let Some(index) = self.selected_index() {
            return (Arc::clone(&self.options[index].label), false);
        }
        (
            self.placeholder.clone().unwrap_or_else(|| Arc::from("")),
            true,
        )
    }

    /// The hint of the option the field shows; none over a placeholder.
    pub fn display_hint(&self) -> Option<Arc<str>> {
        self.selected_index()
            .and_then(|index| self.options[index].hint.clone())
    }

    /// The picture of the option the field shows; none over a placeholder.
    pub fn display_image(&self) -> Option<TextureSlotName> {
        self.selected_index()
            .and_then(|index| self.options[index].image.clone())
    }

    pub fn toggle_open(&mut self) -> bool {
        if self.inactive() {
            return false;
        }
        let highlighted = self.selected_index().or_else(|| self.first_enabled());
        self.menu.set_opened(!self.menu.opened, || highlighted);
        true
    }

    pub fn close(&mut self) {
        self.menu.close();
    }

    pub fn highlight_delta(&mut self, delta: i32) -> bool {
        if self.inactive() {
            return false;
        }
        let options = &self.options;
        self.menu
            .step(options.len(), delta, |index| !options[index].disabled)
    }

    pub fn commit_highlighted(&mut self) -> Option<SelectChanged> {
        let index = self.menu.highlighted?;
        self.select_index(index)
    }

    pub fn select_index(&mut self, index: usize) -> Option<SelectChanged> {
        let option = self.options.get(index)?;
        if option.disabled || self.inactive() {
            return None;
        }
        let changed = self.value.as_deref() != Some(&*option.value);
        self.value = Some(Arc::clone(&option.value));
        self.close();
        changed.then(|| SelectChanged {
            value: Arc::clone(self.value.as_ref().expect("selected value")),
        })
    }

    fn first_enabled(&self) -> Option<usize> {
        self.options.iter().position(|option| !option.disabled)
    }

    pub(crate) fn effective_style(&self, recipe: &nana_ui_core::SelectRecipe) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(if self.inactive() {
            recipe.field.disabled_foreground
        } else if self.display_label().1 {
            recipe.field.placeholder
        } else {
            recipe.field.foreground
        }));
        style.set_background(Some(if self.inactive() {
            recipe.inactive_background
        } else {
            recipe.field.background
        }));
        style.apply_select_states(
            recipe,
            self.invalid,
            self.menu.opened,
            recipe.select_focus_border,
        );
        let has_explicit_height = style.layout.height.is_some();
        let needs_height = style.control_height_step().is_none() && !has_explicit_height;
        // The trigger's corner is the recipe's unless the application
        // named a step or wrote a number of its own.
        let needs_radius = style.layout.border_radius.is_none()
            && style.layout.paint.border_radii.is_none()
            && style.radius_tier().is_none()
            && style.corner_radii_tiers().is_none()
            && style.shape_role().is_none();
        {
            let layout = Arc::make_mut(&mut style.layout);
            if layout.width.is_none() {
                layout.width = Some(LengthSpec::Fill);
            }
            // The resting edge is the theme's hairline; an invalid open
            // trigger takes the width the installed recipe spent for it.
            let invalid_open = self.invalid && self.menu.opened;
            layout.border_width = Some(if invalid_open {
                recipe.invalid_open_border_width
            } else {
                nana_ui_core::HAIRLINE
            });
            layout.theme.border_width = (!invalid_open).then(|| {
                nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into()
            });
            layout.white_space = nana_ui_core::WhiteSpaceSpec::Nowrap;
        }
        if needs_radius {
            style.set_shape(Some(nana_ui_core::ShapeRole::Select));
        }
        if has_explicit_height {
            // A CSS/host box is a spent number; don't let the size step
            // write over it.
            style.set_control_height(None);
        } else if needs_height {
            style.set_control_height(Some(nana_ui_core::ControlHeight::Exact(self.size)));
        }
        style.set_control_padding_x(Some(self.size.into()));
        style.text_vertical_alignment = TextVerticalAlignment::Center;
        style
    }
}

impl crate::ComponentView for Select {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::SELECT.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::toggle_select),
        activate_at: Some(crate::AppContext::activate_select_at),
        close_options: Some(|context, entity| {
            context.update_component(entity, |select, _| {
                if !select.menu.opened {
                    return false;
                }
                select.close();
                true
            })
        }),
        capabilities: Some(|caps| {
            caps.add_choice_hook(&SELECT_KEY_HOOKS);
        }),
        pointer: Some(&crate::framework::SELECT_MENU_POINTER),
        a11y: Some(&SELECT_A11Y),
        focus: Some(&SELECT_FOCUS),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // Value/options are application state; the open menu, its keyboard
        // highlight and its scroll belong to the current interaction while
        // those props agree.
        if next.inactive() {
            next.close();
        } else if self.value == next.value && self.options == next.options {
            next.menu.carry(&self.menu);
        }
        *self = next;
    }

    fn announce_change(&self, previous: &Self, cx: &mut crate::ViewContext<'_, Self>) {
        let open = self.menu_open();
        if open != previous.menu_open() {
            cx.emit(SelectToggled { open });
        }
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "select".into(),
        }
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_SELECT
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_MENU)
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let (label, placeholder) = self.display_label();
        let hint = self.display_hint();
        let visual = SelectVisual {
            label: Arc::clone(&label),
            hint: hint.clone(),
            image: self.display_image(),
            placeholder,
            size: self.size,
            opened: self.menu_open(),
            invalid: self.invalid,
            loading: self.loading,
            options: self
                .options
                .iter()
                .map(|option| SelectOptionData {
                    // Known by its value to assistive technology; the
                    // option the field holds reads as the chosen one.
                    key: Some(crate::menus::menu_item_key(&option.value)),
                    label: Arc::clone(&option.label),
                    content: option.content.clone(),
                    hint: option.hint.clone(),
                    hint_fill: None,
                    disabled: option.disabled,
                    checked: false,
                    icon: None,
                    image: option.image.clone(),
                    accessible_name: None,
                    mark: crate::MenuItemMark::Radio(self.value.as_deref() == Some(&*option.value)),
                })
                .collect(),
            highlighted: self.menu.highlighted,
            menu_scroll: self.menu.scroll,
            menu_room: menu_room(self.menu_open(), id, world),
            checkable: false,
            fit_options: self.fit_options,
            overlay_mount: self.overlay_mount,
            trigger_content: None,
            bare: false,
        };
        if world.widget_visual_as::<SelectVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        if world.text(id) != Some(label.as_ref()) {
            mutations.set_text(
                id,
                TextContent {
                    value: label.to_string().into(),
                },
            );
        }
        let select_recipe = world.node_theme(id).recipes().select();
        project_common(
            id,
            world,
            mutations,
            &self.effective_style(select_recipe),
            InteractionState {
                pointer_events: !self.inactive(),
                focusable: !self.inactive(),
            },
            AccessibilityState {
                role: AccessibilityRole::ComboBox,
                // Its own name first; else named by its field (a settings
                // row's label, see `MutationQueue::set_labelled_by`), or by
                // the option it shows through its text when nothing names
                // it. The option shown is its value either way, its hint
                // said after it even when the field has no room to draw it.
                label: self.label.clone(),
                description: self.accessible_description.clone(),
                value: (!placeholder).then(|| match &hint {
                    Some(hint) => Arc::from(format!("{label} {hint}")),
                    None => label,
                }),
                disabled: self.inactive(),
                busy: self.loading,
                invalid: self.invalid,
                selected: Some(self.menu_open()),
                ..AccessibilityState::default()
            },
        );
    }
}

/// Slots of the trigger's own chrome, past the label, arrow, hint and image
/// and clear of the open menu's.
const HANDLE_DIVIDER_SLOT: u64 = 1 << 20;
const HIGH_CONTRAST_EDGE_SLOT: u64 = HANDLE_DIVIDER_SLOT + 1;
const FOCUS_RING_SLOT: u64 = HANDLE_DIVIDER_SLOT + 2;

/// Retained visual state for `Select`, `Dropdown`, and `SearchDropdown`.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectVisual {
    pub label: Arc<str>,
    /// The quieter text drawn after `label` in the field: the hint of the
    /// option it shows. See [`SelectOption::hint`].
    pub hint: Option<Arc<str>>,
    /// The round picture in front of `label`: the image of the option it
    /// shows. See [`SelectOption::image`].
    pub image: Option<TextureSlotName>,
    pub placeholder: bool,
    pub size: ControlSize,
    pub opened: bool,
    pub invalid: bool,
    pub loading: bool,
    pub options: Arc<[SelectOptionData]>,
    pub highlighted: Option<usize>,
    /// How the open menu's rows are scrolled and its scrollbar held.
    pub menu_scroll: SelectMenuScroll,
    /// Where the open menu can be seen, taken when the field last
    /// projected and again after each layout pass that moves it;
    /// `None` before it has been laid out.
    pub menu_room: Option<crate::SelectMenuRoom>,
    /// Whether this menu can ever draw check marks (a multi-select
    /// dropdown). The check lane is reserved for the whole menu when it
    /// can, so labels do not shift as options are checked and unchecked.
    pub checkable: bool,
    /// Whether the field's content holds its widest option and its arrow,
    /// as a native `<select>` sizes itself, rather than only the label it
    /// shows. See [`Select::fit_options`].
    pub fit_options: bool,
    /// Visual mounting scope of the open dropdown menu (`NearestModal`,
    /// `TopLayer`, or `Inline`). The closed field remains in-flow.
    pub overlay_mount: nana_ui_core::OverlayMount,
    /// Optional custom trigger node replacing the default text/arrow field.
    pub trigger_content: Option<StableNodeId>,
    /// The trigger draws no box at rest. See [`crate::Dropdown::bare_trigger`].
    pub bare: bool,
}

/// Resolved geometry for a select / dropdown trigger and its open menu.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectGeometry {
    pub label: ComponentTextRegion,
    /// The shown option's hint after the label, when there is room.
    pub hint: Option<ComponentTextRegion>,
    /// The shown option's picture in front of the label.
    pub image: Option<ComponentImage>,
    pub handle: LayoutBox,
    pub handle_color: [f32; 4],
    pub menu: Option<SelectMenuGeometry>,
}

#[allow(clippy::too_many_arguments)]
fn select_trigger_parts_in(
    bounds: LayoutBox,
    size: ControlSize,
    label: &str,
    hint: Option<&str>,
    image: bool,
    placeholder: bool,
    measure: impl Fn(&str, f32) -> f32,
    natural_label: Option<f32>,
    reverse: bool,
    typography: nana_ui_core::TypographyTokens,
    handle_gap: f32,
) -> crate::layout_engine::parts::ContentParts {
    use crate::LayoutPartKind;
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::{FlexPart, content_parts, flex_parts};
    use nana_ui_core::{AlignSpec, FlexDirection, JustifySpec};
    let handle_width = typography.line.min(bounds.width);
    let image_part = (image && !placeholder).then(|| {
        let extent = image_size(size)
            .min(bounds.height)
            .min((bounds.width - handle_width).max(0.0));
        let mut part = FlexPart::new(LayoutPartKind::LeadingContent, Size::new(extent, extent));
        part.gap_after = IMAGE_GAP;
        part
    });
    let image_lane = image_part.map_or(0.0, |part| part.preferred.width + part.gap_after);
    let label_area = (bounds.width - handle_width - handle_gap - image_lane).max(0.0);
    let label_natural =
        natural_label.unwrap_or_else(|| measure(label, size.text_size_in(typography)));
    let hint_size = size.caption_size_in(typography);
    let hint_natural = hint
        .filter(|hint| !placeholder && !hint.is_empty())
        .map(|hint| measure(hint, hint_size));
    let hint_fits = hint_natural.is_some_and(|hint| {
        let room = (label_area - label_natural.min(label_area) - HINT_GAP).max(0.0);
        room >= hint.min(nana_ui_core::space::XXXL)
    });
    let label_width = if hint_fits {
        label_natural.min(label_area)
    } else {
        label_area
    };
    let mut label_part = FlexPart::new(
        LayoutPartKind::TextContent,
        Size::new(label_width, bounds.height),
    );
    label_part.align = AlignSpec::Stretch;
    label_part.grow = if !hint_fits { 1.0 } else { 0.0 };
    label_part.gap_after = if hint_fits { HINT_GAP } else { 0.0 };
    let hint_part = hint_fits.then(|| {
        let mut part = FlexPart::new(
            LayoutPartKind::Hint,
            Size::new(hint_natural.unwrap_or(0.0), bounds.height),
        );
        part.align = AlignSpec::Stretch;
        part.shrink = 1.0;
        part
    });
    let mut spacer = FlexPart::new(LayoutPartKind::ComponentContent, Size::default());
    spacer.grow = if hint_fits { 1.0 } else { 0.0 };
    spacer.gap_after = handle_gap;
    let handle = FlexPart::new(
        LayoutPartKind::TrailingContent,
        Size::new(handle_width, bounds.height),
    );
    let solved = flex_parts(
        bounds,
        FlexDirection::Row,
        JustifySpec::Start,
        reverse,
        [
            image_part,
            Some(label_part),
            hint_part,
            Some(spacer),
            Some(handle),
        ],
    );
    content_parts([solved[1], solved[2], solved[4], solved[0]])
}

impl SelectVisual {
    pub(crate) fn content_parts_for(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        content: LayoutBox,
    ) -> crate::layout_engine::parts::ContentParts {
        let reverse = world
            .computed_style(id)
            .is_some_and(|style| style.direction == nana_ui_core::DirSpec::Rtl);
        let typography = world.node_theme(id).typography();
        let measure = world.chrome_text_measure(id);
        let natural_label = self.fit_options.then(|| {
            self.options
                .iter()
                .map(|option| {
                    measure.width(&option.label, self.size.text_size_in(typography), None)
                })
                .fold(0.0, f32::max)
        });
        select_trigger_parts_in(
            content,
            self.size,
            &self.label,
            self.hint.as_deref(),
            self.image.is_some(),
            self.placeholder,
            |text, size| measure.width(text, size, None),
            natural_label.or_else(|| world.text_natural_width(id)),
            reverse,
            typography,
            self.handle_gap(world.node_theme(id)),
        )
    }

    /// What the divider before the arrow keeps clear on its value side.
    fn handle_gap(&self, theme: &nana_ui_core::CompiledTheme) -> f32 {
        if self.handle_divider(theme).is_some() {
            theme.spacing().xs
        } else {
            0.0
        }
    }

    /// The rule before the arrow. A bare trigger has no box for it to cross.
    fn handle_divider(
        &self,
        theme: &nana_ui_core::CompiledTheme,
    ) -> Option<nana_ui_core::SemanticColorMix> {
        theme
            .recipes()
            .select()
            .handle_divider
            .filter(|_| !self.bare)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn geometry_from_parts(
        &self,
        bounds: LayoutBox,
        menu_room: Option<crate::SelectMenuRoom>,
        viewport: Option<crate::LayoutViewport>,
        style: &ComputedStyle,
        style_model: nana_ui_core::StyleModelRef,
        theme: &nana_ui_core::CompiledTheme,
        parts: &crate::layout_engine::parts::ContentParts,
        measure: crate::text_width::ChromeTextMeasure<'_>,
        fitted_options: Option<f32>,
    ) -> SelectGeometry {
        select_geometry(
            bounds,
            &self.label,
            self.hint.as_ref(),
            self.image.as_ref(),
            self.placeholder,
            self.size,
            self.opened,
            &self.options,
            self.highlighted,
            self.menu_scroll,
            menu_room,
            style,
            style_model,
            theme,
            viewport,
            self.checkable,
            parts,
            measure,
            fitted_options,
        )
    }

    pub(crate) fn fitted_options_changed(&self, other: &Self) -> bool {
        match (self.fit_options, other.fit_options) {
            (false, false) => false,
            (true, true) => !self
                .options
                .iter()
                .map(|option| (&option.label, &option.hint))
                .eq(other
                    .options
                    .iter()
                    .map(|option| (&option.label, &option.hint))),
            _ => true,
        }
    }

    pub(crate) fn menu_hit_shape(
        &self,
    ) -> Option<(ControlSize, usize, Option<crate::SelectMenuRoom>)> {
        self.opened
            .then_some((self.size, self.options.len(), self.menu_room))
    }
}

impl crate::WidgetVisual for SelectVisual {
    fn replaced_by(
        &self,
        world: &mut crate::UiWorld,
        id: crate::StableNodeId,
        next: Option<&crate::WidgetVisualHandle>,
    ) -> crate::VisualReplace {
        let _ = (world, id);
        let next = next.and_then(|next| next.downcast_ref::<Self>());
        // The open menu is a list box of virtual options: they follow its
        // rows, its highlight, and where it is placed and scrolled.
        let accessibility_subtree = next.is_none_or(|next| {
            self.opened != next.opened
                || (next.opened
                    && (self.options != next.options
                        || self.highlighted != next.highlighted
                        || self.menu_scroll.offset != next.menu_scroll.offset
                        || self.menu_room != next.menu_room
                        || self.size != next.size
                        || self.fit_options != next.fit_options))
        });
        crate::VisualReplace {
            accessibility_subtree,
            input: self.menu_hit_shape() != next.and_then(Self::menu_hit_shape),
            text_content: match next {
                Some(next) => self.fitted_options_changed(next),
                None => self.fit_options,
            },
            overlay_mount: next.is_some_and(|next| {
                self.opened && next.opened && self.overlay_mount != next.overlay_mount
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
            accessibility_subtree: true,
            input: self.menu_hit_shape().is_some(),
            text_content: self.fit_options,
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
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SELECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_MENU)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SCROLLBAR)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SHAPE)
    }

    fn measures_text(&self) -> bool {
        true
    }

    fn role(&self) -> crate::VisualRole {
        crate::VisualRole::VIRTUAL_NODES
            .union(crate::VisualRole::MENU_ROOM)
            .when(self.opened)
    }

    fn adjust_accessibility_node(&self, node: &mut crate::AccessibilityNode) {
        if node.role == crate::AccessibilityRole::ComboBox {
            node.expanded = Some(self.opened);
            node.selected = None;
        }
    }

    fn project_virtual_accessibility(
        &self,
        world: &UiWorld,
        field: &mut crate::AccessibilityNode,
        pages: &mut Vec<LayoutBox>,
        to_viewport: &mut dyn FnMut(LayoutBox) -> Option<LayoutBox>,
    ) -> Vec<crate::AccessibilityNode> {
        if field.role != crate::AccessibilityRole::ComboBox || !self.opened {
            return Vec::new();
        }
        let (
            Some(SelectGeometry {
                menu: Some(menu), ..
            }),
            Some(listbox),
        ) = (
            world.select_geometry(field.id),
            crate::virtual_listbox_id(field.id),
        )
        else {
            return Vec::new();
        };
        let room = match world.select_menu_room(field.id) {
            Some(room) => Some(LayoutBox {
                x: room.left,
                y: room.top,
                width: room.right - room.left,
                height: room.bottom - room.top,
            }),
            None if world.document_viewport_of(field.id).is_some() => return Vec::new(),
            None => None,
        };
        let seen = |bounds: LayoutBox| match room {
            Some(room) => crate::world::intersect_layout_boxes(bounds, room),
            None => Some(bounds),
        };
        let Some((surface_page, surface)) =
            seen(menu.surface).and_then(|local| Some((local, to_viewport(local)?)))
        else {
            return Vec::new();
        };
        let set_size = u32::try_from(self.options.len()).ok();
        let slots = crate::menu_row_slots(&self.options);
        let mut rows = Vec::with_capacity(self.options.len());
        let mut row_pages = Vec::with_capacity(self.options.len());
        for (index, (option, row)) in self.options.iter().zip(&menu.options).enumerate() {
            let Some((page, bounds)) =
                crate::world::intersect_layout_boxes(row.bounds, menu.viewport)
                    .and_then(seen)
                    .and_then(|local| Some((local, to_viewport(local)?)))
            else {
                continue;
            };
            let Some(id) = crate::virtual_menu_item_id(field.id, slots[index]) else {
                continue;
            };
            if self.highlighted == Some(index) {
                field.active_descendant = Some(id);
            }
            row_pages.push(page);
            rows.push(crate::AccessibilityNode {
                id,
                parent: Some(listbox),
                children: Vec::new(),
                role: crate::AccessibilityRole::ListBoxOption,
                secure: false,
                label: Some(
                    option
                        .accessible_name
                        .clone()
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| Arc::clone(&option.label)),
                ),
                value: None,
                description: option.hint.clone().filter(|hint| !hint.is_empty()),
                role_description: None,
                disabled: option.disabled,
                display_only: false,
                inert: field.inert,
                checked: None,
                mixed: false,
                orientation: None,
                selected: Some(option.mark.checked().unwrap_or(false)),
                level: None,
                expanded: None,
                active_descendant: None,
                position_in_set: u32::try_from(index + 1).ok(),
                set_size,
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
                focused: false,
                bounds,
                transform: None,
                scroll: [0.0, 0.0],
                clip: field.clip,
                writing: field.writing,
            });
        }
        field.children.push(listbox);
        pages.push(surface_page);
        pages.extend(row_pages);
        let mut nodes = Vec::with_capacity(rows.len() + 1);
        nodes.push(crate::AccessibilityNode {
            id: listbox,
            parent: Some(field.id),
            children: rows.iter().map(|row| row.id).collect(),
            role: crate::AccessibilityRole::ListBox,
            secure: false,
            label: field.label.clone(),
            value: None,
            description: None,
            role_description: None,
            disabled: false,
            display_only: false,
            inert: field.inert,
            checked: None,
            mixed: false,
            orientation: None,
            selected: None,
            level: None,
            expanded: None,
            active_descendant: None,
            position_in_set: None,
            set_size,
            multiselectable: self.checkable,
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
            focused: false,
            bounds: surface,
            transform: None,
            scroll: [0.0, 0.0],
            clip: field.clip,
            writing: field.writing,
        });
        nodes.extend(rows);
        nodes
    }

    fn virtual_menu_row_index(&self, slot: u16) -> Option<usize> {
        self.opened
            .then(|| crate::menu_row_index(&self.options, slot))
            .flatten()
    }

    fn fitted_options_width(
        &self,
        _id: StableNodeId,
        style: &ComputedStyle,
        constraints: crate::TextShapeConstraints,
        shape: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> crate::TextMetrics,
    ) -> Option<f32> {
        if !self.fit_options {
            return None;
        }
        let line = crate::TextShapeConstraints {
            max_width: None,
            wrap: false,
            ellipsis: false,
            max_lines: None,
            ..constraints
        };
        self.options
            .iter()
            .map(|option| {
                let label = crate::TextContent::new(Arc::clone(&option.label));
                let width = shape(&label, style, line).width;
                match option.hint.as_ref().filter(|hint| !hint.is_empty()) {
                    Some(hint) => {
                        let hint = crate::TextContent::new(Arc::clone(hint));
                        width + HINT_GAP + shape(&hint, style, line).width
                    }
                    None => width,
                }
            })
            .reduce(f32::max)
    }

    fn keeps_floating_overlay(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        overlay: Option<crate::SceneReuseOverlay>,
    ) -> bool {
        let Some(crate::SceneReuseOverlay::AttachedPopupSurface(Some(surface))) = overlay else {
            return false;
        };
        world
            .local_select_menu_surface(id)
            .is_some_and(|current| crate::world::same_box(current, surface))
    }

    fn stale_menu_room(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> Option<crate::WidgetVisualHandle> {
        if !self.opened {
            return None;
        }
        let room = world.select_menu_room(id);
        (self.menu_room != room).then(|| {
            let mut updated = self.clone();
            updated.menu_room = room;
            crate::WidgetVisualHandle::new(updated)
        })
    }

    fn caps_control_text(&self) -> bool {
        true
    }

    fn offsets_overflowing_inline_text(&self) -> bool {
        true
    }

    fn tracks_text_content_part_budget(&self) -> bool {
        true
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn invalidates_node_text_constraint(&self) -> bool {
        true
    }

    fn is_document_select_target(&self) -> bool {
        true
    }

    fn overlay_mount(&self) -> Option<nana_ui_core::OverlayMount> {
        Some(self.overlay_mount)
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> crate::WidgetVisualContent {
        // Content of the trigger's own sizes the field; only the menu fits.
        if !self.fit_options || self.trigger_content.is_some() {
            return crate::WidgetVisualContent::default();
        }
        crate::WidgetVisualContent {
            width: world.node_theme(id).typography().line
                + self.handle_gap(world.node_theme(id))
                + if self.options.iter().any(|option| option.image.is_some()) {
                    image_size(self.size) + IMAGE_GAP
                } else {
                    0.0
                },
            ..crate::WidgetVisualContent::default()
        }
    }

    fn content_layout_changed(&self, prev: Option<&dyn std::any::Any>) -> bool {
        let Some(old) = prev.and_then(|any| any.downcast_ref::<Self>()) else {
            return true;
        };
        (
            &self.label,
            &self.hint,
            self.placeholder,
            self.size,
            &self.options,
            self.fit_options,
        ) != (
            &old.label,
            &old.hint,
            old.placeholder,
            old.size,
            &old.options,
            old.fit_options,
        )
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(self.content_parts_for(id, world, content))
    }

    fn paint(&self, ctx: &crate::WidgetPaintCtx<'_>) -> crate::WidgetPaintOutput {
        let parts = ctx.content_parts();
        let (menu_room, viewport) =
            ctx.world
                .select_menu_paint_room(ctx.id, self.opened, self.menu_room);
        let fitted = ctx.world.select_fitted_options_width(ctx.id, self);
        let geometry = self.geometry_from_parts(
            ctx.bounds,
            menu_room,
            viewport,
            ctx.style,
            ctx.style_model,
            ctx.theme,
            &parts,
            ctx.world.chrome_text_measure(ctx.id),
            fitted,
        );
        let mut out = crate::WidgetPaintOutput {
            ..crate::WidgetPaintOutput::new()
        };
        if self.trigger_content.is_none() {
            if let Some(image) = geometry.image.as_ref() {
                // Slots 2..=7 are the label, the arrow and the hint; 8 is
                // the open menu's surface.
                crate::widget_visual::push_component_image(&mut out, 9, 10, image, |op| op);
            }
            out.push(
                2,
                crate::WidgetPaintOp::Text(crate::WidgetText {
                    bounds: geometry.label.bounds,
                    content: geometry.label.content,
                    color: geometry.label.color,
                    font_size: geometry.label.font_size,
                    font_weight: geometry.label.font_weight,
                    horizontal_alignment: TextHorizontalAlignment::Start,
                    vertical_alignment: TextVerticalAlignment::Center,
                    ellipsis: true,
                    ..Default::default()
                }),
            );
            if let Some(hint) = geometry.hint {
                // Slots 3..=6 are the handle's strokes.
                out.push(
                    7,
                    crate::WidgetPaintOp::Text(crate::WidgetText {
                        bounds: hint.bounds,
                        content: hint.content,
                        color: hint.color,
                        font_size: hint.font_size,
                        font_weight: hint.font_weight,
                        horizontal_alignment: TextHorizontalAlignment::Start,
                        vertical_alignment: TextVerticalAlignment::Center,
                        ellipsis: true,
                        ..Default::default()
                    }),
                );
            }
            let hairline = ctx.theme.border().hairline;
            let mut center_x = geometry.handle.x + geometry.handle.width / 2.0;
            let center_y = geometry.handle.y + geometry.handle.height / 2.0;
            if let Some(divider) = self.handle_divider(ctx.theme) {
                // The arrow's cell runs from the rule to the trigger's edge.
                let (rule, outer) = if ctx.style.direction == nana_ui_core::DirSpec::Rtl {
                    (geometry.handle.x + geometry.handle.width, ctx.bounds.x)
                } else {
                    (geometry.handle.x, ctx.bounds.x + ctx.bounds.width)
                };
                center_x = (rule + outer) / 2.0;
                let edges = ctx.world.resolved_border_edges(ctx.id);
                out.push(
                    HANDLE_DIVIDER_SLOT,
                    crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                        rect: LayoutBox {
                            x: rule - hairline / 2.0,
                            y: ctx.bounds.y + edges.top,
                            width: hairline,
                            height: (ctx.bounds.height - edges.top - edges.bottom).max(0.0),
                        },
                        fill: Some(divider.resolve(ctx.style_model).as_rgba_array().into()),
                        ..Default::default()
                    }),
                );
            }
            for (index, width) in [8.0_f32, 6.0, 4.0, 2.0].into_iter().enumerate() {
                out.push(
                    3 + index as u64,
                    crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                        rect: LayoutBox {
                            x: center_x - width / 2.0,
                            y: center_y - 1.5 + index as f32,
                            width,
                            height: hairline,
                        },
                        fill: Some(geometry.handle_color.into()),
                        ..Default::default()
                    }),
                );
            }
        }
        let recipe = ctx.theme.recipes().select();
        if !recipe.bordered && !self.bare && !self.invalid && ctx.world.high_contrast() {
            out.push(
                HIGH_CONTRAST_EDGE_SLOT,
                crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                    rect: ctx.bounds,
                    border: Some((
                        ctx.style_model
                            .color(recipe.field.border)
                            .as_rgba_array()
                            .into(),
                        ctx.theme.border().hairline,
                    )),
                    corner_radius: [ctx
                        .world
                        .resolved_border_radius(ctx.id)
                        .unwrap_or_default()
                        .min(ctx.bounds.height / 2.0); 4],
                    ..Default::default()
                }),
            );
        }
        if recipe.focus == nana_ui_core::FocusMark::Ring && ctx.is_focus_visible() {
            out.push(
                FOCUS_RING_SLOT,
                crate::WidgetPaintOp::FocusRing {
                    bounds: ctx.bounds,
                    color: ctx
                        .style_model
                        .color(SemanticColorRole::FocusBorder)
                        .as_rgba_array()
                        .into(),
                    extra_outset: 0.0,
                },
            );
        }
        if let Some(menu) = geometry.menu {
            let menu_recipe = ctx.theme.recipes().menu();
            let select_recipe = ctx.theme.recipes().select();
            let menu_radius = menu_recipe.surface_radius.resolve(ctx.style_model.metrics);
            out.floating_overlay = Some(crate::WidgetFloatingOverlay {
                kind: crate::WidgetFloatingOverlayKind::AttachedPopup,
                overlay_mount: self.overlay_mount,
                trigger_content: self.trigger_content,
            });
            out.push_tagged(
                crate::WidgetTaggedOp::new(
                    crate::SELECT_MENU_SURFACE_SLOT,
                    crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                        rect: menu.surface,
                        fill: Some(menu.background.into()),
                        border: Some((menu.border.into(), menu.border_width)),
                        corner_radius: [menu_radius; 4],
                        elevation: Some(menu.elevation),
                        ..Default::default()
                    }),
                )
                .with_floating_overlay(),
            );
            let clip_radius = (menu_radius - menu.border_width).max(0.0);
            let menu_foreground = ctx
                .style_model
                .color(menu_recipe.item_foreground)
                .as_rgba_array();
            let clip_op = |op: crate::WidgetTaggedOp| {
                op.with_floating_overlay()
                    .with_rounded_extra_clip(menu.viewport, clip_radius)
            };
            for (index, option) in menu.options.iter().enumerate() {
                if option.bounds.y >= menu.viewport.y + menu.viewport.height
                    || option.bounds.y + option.bounds.height <= menu.viewport.y
                {
                    continue;
                }
                if option.checked {
                    out.push_tagged(clip_op(crate::WidgetTaggedOp::new(
                        crate::widget_collection_slot(crate::SELECT_MENU_MARKS, index),
                        crate::WidgetPaintOp::Text(crate::WidgetText {
                            bounds: LayoutBox {
                                x: option.bounds.x,
                                y: option.bounds.y,
                                width: select_recipe.checkmark_width,
                                height: option.bounds.height,
                            },
                            content: crate::TextValue::from("✓"),
                            color: Some(menu_foreground.into()),
                            font_size: option.label.font_size,
                            font_weight: Some(select_recipe.checkmark_weight),
                            horizontal_alignment: TextHorizontalAlignment::Center,
                            vertical_alignment: TextVerticalAlignment::Center,
                            ellipsis: false,
                            ..Default::default()
                        }),
                    )));
                }
                if let Some(background) = option.background {
                    out.push_tagged(clip_op(crate::WidgetTaggedOp::new(
                        crate::widget_collection_slot(crate::SELECT_MENU_BACKGROUNDS, index),
                        crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                            rect: option.bounds,
                            fill: Some(background.into()),
                            corner_radius: [ctx.chrome_radii.menu_row; 4],
                            ..Default::default()
                        }),
                    )));
                }
                if let Some(image) = option.image.as_ref() {
                    crate::widget_visual::push_component_image(
                        &mut out,
                        crate::widget_collection_slot(crate::SELECT_MENU_IMAGE_BACKDROPS, index),
                        crate::widget_collection_slot(crate::SELECT_MENU_IMAGES, index),
                        image,
                        clip_op,
                    );
                }
                out.push_tagged(clip_op(crate::WidgetTaggedOp::new(
                    crate::widget_collection_slot(crate::SELECT_MENU_LABELS, index),
                    crate::WidgetPaintOp::Text(crate::WidgetText {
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
                            .and_then(|content| content.rich_text().cloned()),
                        ..Default::default()
                    }),
                )));
                if let Some((pill, color)) = option.hint_fill {
                    out.push_tagged(clip_op(crate::WidgetTaggedOp::new(
                        // Among the row backgrounds, under every row's
                        // text; past their indices.
                        crate::widget_collection_slot(
                            crate::SELECT_MENU_BACKGROUNDS,
                            index | HINT_FILL_INDEX,
                        ),
                        crate::WidgetPaintOp::Quad(crate::menus::hint_tag_quad(pill, color)),
                    )));
                }
                if let Some(hint) = option.hint.as_ref() {
                    out.push_tagged(clip_op(crate::WidgetTaggedOp::new(
                        crate::widget_collection_slot(crate::SELECT_MENU_HINTS, index),
                        crate::WidgetPaintOp::Text(crate::WidgetText {
                            bounds: hint.bounds,
                            content: hint.content.clone(),
                            color: hint.color,
                            font_size: hint.font_size,
                            font_weight: hint.font_weight,
                            horizontal_alignment: TextHorizontalAlignment::End,
                            vertical_alignment: TextVerticalAlignment::Center,
                            ellipsis: true,
                            ..Default::default()
                        }),
                    )));
                }
            }
            if let Some(bar) = menu.scrollbar.as_ref() {
                crate::select::push_menu_scrollbar_ops(
                    &mut out,
                    crate::SELECT_MENU_SCROLLBAR,
                    bar,
                    clip_op,
                );
            }
        }
        out
    }
}

/// Geometry for a select / dropdown trigger and its open menu.
///
/// `padding` is the inset the node was **laid out** with, not the one it
/// authored. A control that names its inset (`NodeStyle::control_padding_x`)
/// carries no padding on its authored box — that is the point of naming a step
/// instead of spending it — so re-deriving the inset from `source.layout` here
/// reported 0 and left the trigger's label flush against its own border. The
/// caller has already resolved it through `UiWorld::used_layout_padding`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn select_geometry(
    bounds: LayoutBox,
    label: &Arc<str>,
    hint: Option<&Arc<str>>,
    image: Option<&TextureSlotName>,
    placeholder: bool,
    size: ControlSize,
    opened: bool,
    options: &[SelectOptionData],
    highlighted: Option<usize>,
    menu_scroll: SelectMenuScroll,
    menu_room: Option<crate::SelectMenuRoom>,
    style: &ComputedStyle,
    model: nana_ui_core::StyleModelRef,
    theme: &nana_ui_core::CompiledTheme,
    viewport: Option<crate::LayoutViewport>,
    checkable: bool,
    parts: &crate::layout_engine::parts::ContentParts,
    measure: crate::text_width::ChromeTextMeasure<'_>,
    fitted_options: Option<f32>,
) -> SelectGeometry {
    let palette = &model.palette;
    let select_recipe = theme.recipes().select();
    let opacity = model.opacity;
    let color = |role| palette.get_in(role, opacity).as_rgba_array();
    let faint_disabled = color(select_recipe.field.disabled_foreground);
    let recipe_chosen = placeholder || matches!(style.foreground, SemanticColorRole::Faint);
    let text_color = if placeholder {
        color(select_recipe.field.placeholder)
    } else if matches!(style.foreground, SemanticColorRole::Faint) {
        faint_disabled
    } else {
        style
            .color
            .unwrap_or_else(|| color(select_recipe.field.foreground))
    };
    // The node's own colour stays in the space it was written in.
    let label_color = (!recipe_chosen)
        .then(|| style.color_in_authored_space())
        .flatten()
        .unwrap_or_else(|| text_color.into());
    let handle_color = color(select_recipe.handle);
    let menu = opened.then(|| {
        select_menu_geometry(
            bounds,
            size,
            options,
            highlighted,
            menu_scroll,
            model,
            theme,
            menu_room.or_else(|| window_room(viewport)),
            checkable,
            measure,
            fitted_options,
        )
    });
    // The shown option's hint follows its label, as quiet as a menu row's,
    // and gives way first: it takes only what the label leaves.
    let label_box =
        crate::layout_engine::parts::part_bounds(parts, crate::LayoutPartKind::TextContent)
            .unwrap_or_default();
    let hint = hint
        .filter(|hint| !placeholder && !hint.is_empty())
        .and_then(|hint| {
            crate::layout_engine::parts::part_bounds(parts, crate::LayoutPartKind::Hint).map(
                |bounds| ComponentTextRegion {
                    bounds,
                    content: Arc::clone(hint).into(),
                    // A field that has gone faint takes its hint with it.
                    color: Some(if text_color == faint_disabled {
                        text_color.into()
                    } else {
                        color(select_recipe.hint).into()
                    }),
                    font_size: size.caption_size_in(theme.typography()),
                    font_weight: None,
                },
            )
        });
    let handle =
        crate::layout_engine::parts::part_bounds(parts, crate::LayoutPartKind::TrailingContent)
            .unwrap_or_default();
    let image = image.filter(|_| !placeholder).and_then(|slot| {
        crate::layout_engine::parts::part_bounds(parts, crate::LayoutPartKind::LeadingContent)
            .map(|bounds| crate::menus::row_image(slot, bounds, palette))
    });
    SelectGeometry {
        label: ComponentTextRegion {
            bounds: label_box,
            content: Arc::clone(label).into(),
            color: Some(label_color),
            font_size: size.text_size_in(theme.typography()),
            font_weight: None,
        },
        hint,
        image,
        handle,
        handle_color,
        menu,
    }
}

#[allow(clippy::too_many_arguments)]
fn select_menu_geometry(
    field: LayoutBox,
    size: ControlSize,
    options: &[SelectOptionData],
    highlighted: Option<usize>,
    menu_scroll: SelectMenuScroll,
    model: nana_ui_core::StyleModelRef,
    theme: &nana_ui_core::CompiledTheme,
    room: Option<crate::SelectMenuRoom>,
    checkable: bool,
    measure: crate::text_width::ChromeTextMeasure<'_>,
    fitted_options: Option<f32>,
) -> SelectMenuGeometry {
    let palette = &model.palette;
    let metrics = model.metrics;
    let menu = theme.recipes().menu();
    let select_recipe = theme.recipes().select();
    let scrollbars = theme.recipes().scrollbar();
    let menu_pad = theme.spacing().resolve(menu.surface_padding);
    let menu_item_gap = theme.spacing().resolve(menu.item_gap);
    let opacity = model.opacity;
    let color = |role| palette.get_in(role, opacity).as_rgba_array();
    let item_height = size.height_in(metrics);
    let count = options.len().max(1) as f32;
    let natural_height =
        menu_pad * 2.0 + count * item_height + (count - 1.0).max(0.0) * menu_item_gap;
    // Reserved for the whole menu when the menu *can* check, not when one
    // option currently is: deriving it from `any(checked)` shifted every label
    // 16px sideways the moment the first option became checked.
    let check_reserve = if checkable {
        theme.typography().line
    } else {
        0.0
    };
    let surface = select_menu_surface(
        field,
        size,
        options,
        model,
        theme,
        room,
        checkable,
        fitted_options,
    );
    let height = surface.height;
    // A surface capped short of its rows scrolls them inside its border and
    // cuts them there, the way CSS clips a scroll container's content at its
    // padding box; drawing them on past it painted over whatever was below.
    let rows_viewport = LayoutBox {
        x: surface.x + MENU_BORDER,
        y: surface.y + MENU_BORDER,
        width: (surface.width - MENU_BORDER * 2.0).max(0.0),
        height: (surface.height - MENU_BORDER * 2.0).max(0.0),
    };
    let max_scroll = (natural_height - height).max(0.0);
    let scroll = menu_scroll_offset(
        menu_scroll.offset,
        highlighted,
        item_height,
        height,
        max_scroll,
        menu_pad,
        menu_item_gap,
    );
    let scrollbar = (max_scroll > 0.0)
        .then(|| {
            let inner_radius = (menu.surface_radius.resolve(metrics) - MENU_BORDER).max(0.0);
            menu_scrollbar(
                rows_viewport,
                Some((rows_viewport, inner_radius)),
                natural_height,
                height,
                scroll,
                menu_scroll,
                model,
                scrollbars,
            )
        })
        .flatten();
    // The rows leave the bar its lane, so its thumb never covers a label, a
    // hint or a highlight.
    let rows_x = surface.x + menu_pad;
    let rows_right = scrollbar.map_or(surface.x + surface.width - menu_pad, |bar| bar.lane.x);
    let options = options
        .iter()
        .enumerate()
        .map(|(index, option)| {
            let y = surface.y + menu_pad + index as f32 * (item_height + menu_item_gap) - scroll;
            let selected = highlighted == Some(index);
            let bounds = LayoutBox {
                x: rows_x,
                y,
                width: (rows_right - rows_x).max(0.0),
                height: item_height,
            };
            let mut label_box = LayoutBox {
                x: bounds.x + size.padding_x_in(metrics) + check_reserve,
                y: bounds.y,
                width: (bounds.width - size.padding_x_in(metrics) * 2.0 - check_reserve).max(0.0),
                height: bounds.height,
            };
            let image = option.image.as_ref().map(|slot| {
                let extent = image_size(size).min(bounds.height);
                let image = crate::menus::row_image(
                    slot,
                    LayoutBox {
                        x: label_box.x,
                        y: bounds.y + (bounds.height - extent) / 2.0,
                        width: extent,
                        height: extent,
                    },
                    palette,
                );
                let lane = (extent + IMAGE_GAP).min(label_box.width);
                label_box.x += lane;
                label_box.width -= lane;
                image
            });
            // Measuring a hint shapes text; a row out of sight is not drawn.
            let hint = overlaps_vertically(bounds, rows_viewport)
                .then(|| {
                    menu_option_hint(
                        option,
                        &mut label_box,
                        size,
                        palette,
                        opacity,
                        menu,
                        theme.spacing().sm,
                        theme.typography(),
                        measure,
                    )
                })
                .flatten();
            let (hint, hint_fill) = hint.map_or((None, None), |(hint, fill)| (Some(hint), fill));
            crate::SelectOptionGeometry {
                bounds,
                hint_fill,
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
                    font_weight: None,
                },
                rich_content: option.content.clone(),
                hint,
                selected,
                checked: option.checked,
                disabled: option.disabled,
                background: selected.then(|| color(select_recipe.menu_selected_background)),
                icon: None,
                image,
            }
        })
        .collect();
    SelectMenuGeometry {
        surface,
        viewport: rows_viewport,
        border_width: MENU_BORDER,
        scroll,
        max_scroll,
        scrollbar,
        elevation: ComponentElevation::from_shadow(
            theme.effects().shadow(select_recipe.menu_elevation),
        ),
        background: color(menu.surface_background),
        border: color(menu.surface_border),
        options,
    }
}

/// Where an open menu's surface stands and how big it is, in its field's
/// space: below the field, or above it when only that side has room, capped
/// to its room. Everything else the menu places follows from this box and
/// the field's own state, so a field whose box only moved keeps the menu it
/// had while this box is the same ([`crate::UiWorld::local_select_menu_surface`]).
#[allow(clippy::too_many_arguments)]
pub(crate) fn select_menu_surface(
    field: LayoutBox,
    size: ControlSize,
    options: &[SelectOptionData],
    model: nana_ui_core::StyleModelRef,
    theme: &nana_ui_core::CompiledTheme,
    room: Option<crate::SelectMenuRoom>,
    checkable: bool,
    fitted_options: Option<f32>,
) -> LayoutBox {
    let metrics = model.metrics;
    let menu = theme.recipes().menu();
    let scrollbars = theme.recipes().scrollbar();
    let menu_pad = theme.spacing().resolve(menu.surface_padding);
    let menu_item_gap = theme.spacing().resolve(menu.item_gap);
    let item_height = size.height_in(metrics);
    let count = options.len().max(1) as f32;
    let natural_height =
        menu_pad * 2.0 + count * item_height + (count - 1.0).max(0.0) * menu_item_gap;
    let (surface_y, height) = resolve_menu_vertical(field, natural_height, room);
    let check_reserve = if checkable {
        theme.typography().line
    } else {
        0.0
    };
    // A row with a picture fronts its label with it; a menu that fits its
    // options holds that lane beside the widest label.
    let image_lane = image_size(size) + IMAGE_GAP;
    let image_reserve = if options.iter().any(|option| option.image.is_some()) {
        image_lane
    } else {
        0.0
    };
    // A menu that fits its options holds the widest row, though its field
    // was given less, and the lane a scrolling menu's bar takes from its rows.
    let fitted_width = fitted_options.map(|widest| {
        let bar = metrics.scrollbar;
        let lane = if natural_height > height
            && scrollbars.visibility != nana_ui_core::ScrollbarVisibility::Hidden
        {
            (MENU_BORDER + bar.track_inset + bar.thickness - menu_pad).max(0.0)
        } else {
            0.0
        };
        // A tag is wider than its text by its padding.
        let tag_reserve = if options.iter().any(|option| option.hint_fill.is_some()) {
            2.0 * theme.spacing().sm
        } else {
            0.0
        };
        widest
            + menu_pad * 2.0
            + size.padding_x_in(metrics) * 2.0
            + tag_reserve
            + check_reserve
            + image_reserve
            + lane
    });
    let (surface_x, width) = resolve_menu_horizontal(field, fitted_width, room);
    LayoutBox {
        x: surface_x,
        y: surface_y,
        width,
        height,
    }
}

/// The widest row's label and hint on one line each, as the menu draws them.
fn widest_option(
    options: &[SelectOptionData],
    size: ControlSize,
    typography: nana_ui_core::TypographyTokens,
    measure: crate::text_width::ChromeTextMeasure<'_>,
) -> f32 {
    options
        .iter()
        .map(|option| {
            let label = measure.width(&option.label, size.text_size_in(typography), None);
            match option.hint.as_ref().filter(|hint| !hint.is_empty()) {
                Some(hint) => {
                    label + HINT_GAP + measure.width(hint, size.caption_size_in(typography), None)
                }
                None => label,
            }
        })
        .fold(0.0, f32::max)
}

/// A menu row's hint at its end, a step smaller and quieter than the label,
/// as an action menu draws its own. The label keeps its natural width first;
/// the hint takes what is left and ellipsizes, and under the smallest
/// readable width it is not drawn. `label_box` gives up the hint's share.
fn menu_option_hint(
    option: &SelectOptionData,
    label_box: &mut LayoutBox,
    size: ControlSize,
    palette: &SemanticPalette,
    opacity: nana_ui_core::OpacityTokens,
    menu: &nana_ui_core::MenuRecipe,
    tag_pad: f32,
    typography: nana_ui_core::TypographyTokens,
    measure: crate::text_width::ChromeTextMeasure<'_>,
) -> Option<(ComponentTextRegion, Option<(LayoutBox, [f32; 4])>)> {
    let hint = option.hint.as_ref().filter(|hint| !hint.is_empty())?;
    let hint_size = size.caption_size_in(typography);
    let tag_pad = option.hint_fill.map_or(0.0, |_| tag_pad);
    let (new_label, hint_bounds) = crate::menus::menu_option_text_boxes(
        *label_box,
        &option.label,
        Some(hint),
        size.text_size_in(typography),
        hint_size,
        tag_pad,
        HINT_GAP,
        nana_ui_core::space::XXXL,
        |text, size| measure.width(text, size, None),
    );
    *label_box = new_label;
    let role = if option.disabled {
        menu.item_disabled_foreground
    } else {
        menu.item_hint
    };
    let mut bounds = hint_bounds?;
    let fill = option.hint_fill.map(|fill| {
        let (pill, text) = crate::menus::hint_tag_boxes(bounds, tag_pad, typography.line);
        bounds = text;
        (pill, palette.get_in(fill, opacity).as_rgba_array())
    });
    let region = ComponentTextRegion {
        bounds,
        content: Arc::clone(hint).into(),
        color: Some(palette.get_in(role, opacity).as_rgba_array().into()),
        font_size: hint_size,
        font_weight: None,
    };
    Some((region, fill))
}

/// A label and its hint as one line, where only one text fits: a searchable
/// field showing its choice.
/// Splits option content into the label rows lay out and the fill-colour
/// spans they paint over it. Option rows are data, not retained paragraphs:
/// atomic children and spans that shape, decorate or mark have nowhere to
/// live there, so debug builds refuse them and release builds keep the text.
pub(crate) fn option_content(
    content: crate::InlineContent,
) -> (Arc<str>, Option<Arc<crate::InlineContent>>) {
    let content = content.normalized();
    debug_assert!(
        content.atoms().is_empty(),
        "option rows have no retained children for atomic content"
    );
    if !content.atoms().is_empty() {
        return (Arc::from(content.text().replace('\u{fffc}', "")), None);
    }
    let label = Arc::clone(content.shared_text());
    let Some(rich) = content.rich_text() else {
        return (label, None);
    };
    debug_assert!(
        rich.objects().is_empty() && rich.rubies().is_empty(),
        "option rows paint fill colour only"
    );
    let mut fills = nana_ui_core::RichText::new(Arc::clone(&label));
    for (range, span) in rich.spans().iter() {
        let fill = span
            .paint
            .color
            .map(|color| nana_ui_core::RichSpanStyle::new().color(color));
        debug_assert!(
            fill.as_ref().unwrap_or(&nana_ui_core::RichSpanStyle::new()) == span,
            "option rows paint fill colour only"
        );
        if let Some(fill) = fill {
            fills = fills.with_span(range, fill);
        }
    }
    let fills = crate::InlineContent::from(fills);
    let content = (!matches!(fills, crate::InlineContent::PlainText(_))).then(|| Arc::new(fills));
    (label, content)
}

pub(crate) fn menu_option_label(option: &SelectOptionData) -> Arc<str> {
    match option.hint.as_ref() {
        Some(hint) if !hint.is_empty() => Arc::from(format!("{}  ·  {hint}", option.label)),
        _ => Arc::clone(&option.label),
    }
}

/// The enabled row under a point, as the menu draws it: only inside the
/// viewport the rows are cut to, and never on the scrollbar's lane.
pub(crate) fn select_option_at(menu: &SelectMenuGeometry, x: f32, y: f32) -> Option<usize> {
    if !menu.viewport.contains(x, y) || menu.scrollbar.is_some_and(|bar| bar.contains(x, y)) {
        return None;
    }
    menu.options
        .iter()
        .position(|option| !option.disabled && option.bounds.contains(x, y))
}

/// How far an open menu's rows sit scrolled: `offset` clamped to what they
/// can scroll. Before anything has scrolled them (`None`) the highlighted
/// row, the chosen one as the menu opens, sits in the middle where the list
/// allows.
pub(crate) fn push_menu_scrollbar_ops(
    out: &mut crate::WidgetPaintOutput,
    collection: u32,
    bar: &crate::ScrollbarBar,
    mut wrap: impl FnMut(crate::WidgetTaggedOp) -> crate::WidgetTaggedOp,
) {
    if let Some(background) = bar.track_background {
        out.push_tagged(wrap(crate::WidgetTaggedOp::new(
            crate::widget_collection_slot(collection, 0),
            crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                rect: bar.track,
                fill: Some(background.into()),
                border: bar.track_border.map(|c| (c.into(), bar.border_width)),
                corner_radius: [bar.track_radius; 4],
                ..Default::default()
            }),
        )));
    }
    out.push_tagged(wrap(crate::WidgetTaggedOp::new(
        crate::widget_collection_slot(collection, 1),
        crate::WidgetPaintOp::Quad(crate::WidgetQuad {
            rect: bar.thumb,
            fill: Some(bar.thumb_background.into()),
            border: bar.thumb_border.map(|c| (c.into(), bar.border_width)),
            corner_radius: [bar.thumb_radius; 4],
            ..Default::default()
        }),
    )));
}

pub(crate) fn menu_scroll_offset(
    offset: Option<f32>,
    highlighted: Option<usize>,
    item_height: f32,
    height: f32,
    max_scroll: f32,
    menu_pad: f32,
    menu_item_gap: f32,
) -> f32 {
    if max_scroll <= 0.0 {
        return 0.0;
    }
    let offset = offset.unwrap_or_else(|| {
        highlighted.map_or(0.0, |row| {
            menu_pad + row as f32 * (item_height + menu_item_gap) + (item_height - height) / 2.0
        })
    });
    if offset.is_finite() {
        offset.clamp(0.0, max_scroll)
    } else {
        0.0
    }
}

pub(crate) fn reveal_row_bounds_offset(
    bounds: LayoutBox,
    top: f32,
    bottom: f32,
    scroll: f32,
    max_scroll: f32,
) -> f32 {
    let offset = if bounds.y < top {
        scroll - (top - bounds.y)
    } else if bounds.y + bounds.height > bottom {
        scroll + (bounds.y + bounds.height - bottom)
    } else {
        scroll
    };
    offset.clamp(0.0, max_scroll)
}

/// The offset that shows `row` of an open menu whole, inside the surface's
/// padding, moving the rows as little as it can from where they are.
pub(crate) fn menu_offset_revealing(menu: &SelectMenuGeometry, row: usize) -> Option<f32> {
    let bounds = menu.options.get(row)?.bounds;
    let menu_pad = (bounds.x - menu.surface.x).max(0.0);
    let top = menu.surface.y + menu_pad;
    let bottom = menu.surface.y + menu.surface.height - menu_pad;
    Some(reveal_row_bounds_offset(
        bounds,
        top,
        bottom,
        menu.scroll,
        menu.max_scroll,
    ))
}

/// After the keyboard moves the highlight to `row`, scroll the menu, as
/// `menu` last drew it, just far enough to show that row.
pub(crate) fn reveal_menu_row(
    scroll: &mut SelectMenuScroll,
    menu: Option<&SelectMenuGeometry>,
    row: Option<usize>,
) {
    if let (Some(menu), Some(row)) = (menu, row)
        && let Some(offset) = menu_offset_revealing(menu, row)
    {
        scroll.offset = Some(offset);
    }
}

/// The bar beside an open menu's overflowing rows, built like every scroll
/// view's: the installed scrollbar metrics, the theme's recipe, the lane
/// inside the surface's border. A menu is open only while it is in use, so
/// its bar shows for as long as the rows overflow, unless the theme hides
/// scrollbars; a resident policy adds the resting track. The thumb is at its
/// active thickness while the lane is hot or the thumb is dragged.
#[allow(clippy::too_many_arguments)]
pub(crate) fn menu_scrollbar(
    rows_viewport: LayoutBox,
    enclosing: Option<(LayoutBox, f32)>,
    content: f32,
    viewport: f32,
    offset: f32,
    state: SelectMenuScroll,
    model: nana_ui_core::StyleModelRef,
    recipe: &nana_ui_core::ScrollbarRecipe,
) -> Option<crate::ScrollbarBar> {
    use nana_ui_core::{ScrollbarAxis, ScrollbarRect, ScrollbarVisibility};
    if recipe.visibility == ScrollbarVisibility::Hidden {
        return None;
    }
    let dragging = state.drag.is_some();
    let expand = f32::from(u8::from(state.hot || dragging));
    let padding_box = ScrollbarRect {
        x: rows_viewport.x,
        y: rows_viewport.y,
        width: rows_viewport.width,
        height: rows_viewport.height,
    };
    let end_insets = enclosing.map_or([0.0, 0.0], |(surface, radius)| {
        let enclosing_box = ScrollbarRect {
            x: surface.x,
            y: surface.y,
            width: surface.width,
            height: surface.height,
        };
        nana_ui_core::scrollbar_corner_end_insets(
            ScrollbarAxis::Vertical,
            padding_box,
            enclosing_box,
            [radius; 4],
            model.metrics.scrollbar,
        )
    });
    let layout = nana_ui_core::scrollbar_layout_with_end_insets(
        ScrollbarAxis::Vertical,
        padding_box,
        false,
        end_insets,
        nana_ui_core::ScrollbarExtent {
            viewport,
            content,
            offset,
            min_offset: 0.0,
        },
        expand,
        model.metrics.scrollbar,
    )?;
    let paint = recipe.paint(
        model,
        None,
        nana_ui_core::ScrollbarPaintState {
            presence: 1.0,
            expand,
            dragging,
            resident: recipe.visibility == ScrollbarVisibility::Always,
        },
    );
    let layout_box = |rect: ScrollbarRect| LayoutBox {
        x: rect.x,
        y: rect.y,
        width: rect.width,
        height: rect.height,
    };
    Some(crate::ScrollbarBar {
        lane: layout_box(layout.lane),
        track: layout_box(layout.track),
        thumb: layout_box(layout.thumb),
        track_background: paint.track,
        thumb_background: paint.thumb,
        border_width: MENU_BORDER,
        track_border: paint.track_border,
        thumb_border: paint.thumb_border,
        track_radius: layout.track_radius,
        thumb_radius: layout.thumb_radius,
        min_offset: layout.axis.min_offset,
        max_offset: layout.axis.max_offset,
    })
}

fn overlaps_vertically(row: LayoutBox, viewport: LayoutBox) -> bool {
    row.y < viewport.y + viewport.height && row.y + row.height > viewport.y
}

/// Places the drop-down surface below its field, folding it back inside the
/// room it can be seen in near that room's bottom edge.
///
/// This is the shared anchored placement ([`crate::resolve_anchored_surface`])
/// with [`crate::AnchorOverflow::Cap`]: open downwards; flip above the field
/// when the space below cannot hold the menu but the space above can;
/// otherwise stay on the roomier side and cap the height to it. Without a room
/// (the document has not been laid out yet) the menu keeps its natural
/// downward placement.
fn resolve_menu_vertical(
    field: LayoutBox,
    natural_height: f32,
    room: Option<crate::SelectMenuRoom>,
) -> (f32, f32) {
    let Some(room) = room else {
        return (field.y + field.height, natural_height);
    };
    let surface = drop_down(field, field.width, natural_height, room);
    (surface.y, surface.height)
}

/// The menu's x and width: its field's, or as wide as its widest row when it
/// fits its options and that is wider. A menu wider than its field starts
/// where the field does and moves left as far as it must to end inside the
/// room; one wider than the room is cut to it (the shared placement's cross
/// axis under [`crate::AnchorOverflow::Cap`]).
fn resolve_menu_horizontal(
    field: LayoutBox,
    fitted_width: Option<f32>,
    room: Option<crate::SelectMenuRoom>,
) -> (f32, f32) {
    let Some(fitted) = fitted_width.filter(|fitted| *fitted > field.width) else {
        return (field.x, field.width);
    };
    let Some(room) = room else {
        return (field.x, fitted);
    };
    let surface = drop_down(field, fitted, 0.0, room);
    if surface.width <= field.width {
        return (field.x, field.width);
    }
    (surface.x, surface.width)
}

/// The drop-down hung below `field`, start-aligned, inside `room`.
fn drop_down(field: LayoutBox, width: f32, height: f32, room: crate::SelectMenuRoom) -> LayoutBox {
    crate::popover::resolve_anchored_surface(
        field,
        width,
        height,
        LayoutBox {
            x: room.left,
            y: room.top,
            width: room.right - room.left,
            height: room.bottom - room.top,
        },
        nana_ui_core::PopoverPlacement::Bottom,
        nana_ui_core::PopoverAlignment::Start,
        0.0,
        crate::popover::AnchorOverflow::Cap,
    )
}

/// What an open menu projects as its room: taken now, from the boxes the
/// last layout gave the field and everything above it. A closed menu has
/// none to keep.
pub(crate) fn menu_room(
    open: bool,
    id: StableNodeId,
    world: &UiWorld,
) -> Option<crate::SelectMenuRoom> {
    open.then(|| world.select_menu_room(id)).flatten()
}

/// The room a menu opened before its field projected with a layout has: the
/// window, where the field's own layout box meets it.
pub(crate) fn window_room(
    viewport: Option<crate::LayoutViewport>,
) -> Option<crate::SelectMenuRoom> {
    viewport.map(|viewport| crate::SelectMenuRoom {
        top: 0.0,
        bottom: viewport.height,
        left: 0.0,
        right: viewport.width,
    })
}

/// Re-applies only the metrics `ControlSize` owns onto an existing field style.
///
/// `size()` builders use this instead of rebuilding the whole [`NodeStyle`], so
/// a style the caller supplied keeps its colors, borders and interaction paints.
pub(crate) fn apply_field_size(style: &mut NodeStyle, size: ControlSize) {
    style.set_control_height(Some(nana_ui_core::ControlHeight::Exact(size)));
    style.set_control_padding_x(Some(size.into()));
}

pub(crate) fn field_style_for_size(size: ControlSize) -> NodeStyle {
    NodeStyle {
        layout: Arc::new(nana_ui_core::LayoutStyle {
            width: Some(LengthSpec::Fill),
            border_width: Some(nana_ui_core::HAIRLINE),
            white_space: nana_ui_core::WhiteSpaceSpec::Nowrap,
            ..nana_ui_core::LayoutStyle::default()
        }),
        interaction: InteractionStyle {
            hovered: SemanticPaint {
                border: Some(SemanticColorRole::BorderStrong),
                ..SemanticPaint::default()
            },
            focused: SemanticPaint::FOCUS_FIELD,
            disabled: SemanticPaint {
                foreground: Some(SemanticColorRole::Faint),
                background: Some(SemanticColorRole::Subtle),
                border: Some(SemanticColorRole::Border),
                ..SemanticPaint::default()
            },
            ..InteractionStyle::default()
        }
        .into(),
        text_vertical_alignment: TextVerticalAlignment::Center,
        ..NodeStyle::default()
    }
    .with_shape(Some(nana_ui_core::ShapeRole::Select))
    .with_control_height(Some(nana_ui_core::ControlHeight::Exact(size)))
    .with_control_padding_x(Some(size.into()))
    .with_foreground(Some(SemanticColorRole::Text))
    .with_background(Some(SemanticColorRole::Background))
    .with_border_role(Some(SemanticColorRole::Border))
}

static SELECT_A11Y: crate::framework::A11yBehavior = crate::framework::A11yBehavior {
    activate_select_option: Some(AppContext::activate_select_option),
    set_expanded: Some(|cx, id, expand| cx.set_select_opened(Entity::from_stable_id(id), expand)),
    ..crate::framework::A11yBehavior::EMPTY
};

static SELECT_FOCUS: crate::framework::FocusBehavior = crate::framework::FocusBehavior {
    on_blur_settle: None,
    on_focus_lost: Some(|cx, id| cx.set_select_opened(Entity::from_stable_id(id), false)),
};

/// The router reaches this list's keyboard only once one exists.
static SELECT_KEY_HOOKS: crate::framework::ChoiceKeyHooks = crate::framework::ChoiceKeyHooks {
    adjust: crate::AppContext::adjust_focused_select,
    commit: crate::AppContext::commit_focused_select,
    commit_on_space: true,
};

impl UiWorld {
    pub(crate) fn select_menu_paint_room(
        &self,
        id: StableNodeId,
        opened: bool,
        menu_room: Option<SelectMenuRoom>,
    ) -> (Option<SelectMenuRoom>, Option<crate::LayoutViewport>) {
        if self.geometry_frame_id() == Some(id) {
            (self.local_select_menu_room(id, opened, menu_room), None)
        } else {
            (
                menu_room,
                opened.then(|| self.document_viewport_of(id)).flatten(),
            )
        }
    }

    pub(crate) fn select_fitted_options_width(
        &self,
        id: StableNodeId,
        visual: &SelectVisual,
    ) -> Option<f32> {
        if !visual.fit_options {
            return None;
        }
        // A field with content of its own holds no text for the text pass to
        // measure its options through.
        if visual.trigger_content.is_some() {
            return Some(widest_option(
                &visual.options,
                visual.size,
                self.node_theme(id).typography(),
                self.chrome_text_measure(id),
            ));
        }
        self.text_natural_width(id)
            .or_else(|| self.text_metrics(id).map(|metrics| metrics.width))
    }

    /// Where `id`'s open menu surface stands in the field's own coordinates
    /// now, as `local_widget_paint` would place it: the one part of an open
    /// field's record that depends on where the field stands.
    pub(crate) fn local_select_menu_surface(&self, id: StableNodeId) -> Option<LayoutBox> {
        let Some(
            visual @ SelectVisual {
                opened: true,
                size,
                options,
                menu_room,
                checkable,
                ..
            },
        ) = self.widget_visual_as::<SelectVisual>(id)
        else {
            return None;
        };
        let (bounds, room, fitted) = self.with_geometry_frame(Some(id), false, || {
            (
                self.component_layout_box(id),
                self.local_select_menu_room(id, true, *menu_room),
                self.select_fitted_options_width(id, visual),
            )
        });
        let node_theme = self.node_theme(id);
        let style_model = self.node_style_model(id);
        Some(select_menu_surface(
            bounds?,
            *size,
            options,
            style_model,
            node_theme,
            room,
            *checkable,
            fitted,
        ))
    }

    /// Page-space geometry of a [`SelectVisual`] node, matching extraction.
    pub fn select_geometry(&self, id: StableNodeId) -> Option<SelectGeometry> {
        self.query_visual_geometry::<SelectVisual, _>(id, true, None, false, |visual, style| {
            let style = style?;
            let bounds = self.component_layout_box(id)?;
            let style_model = self.node_style_model(id);
            let node_theme = self.node_theme(id);
            let parts = self.component_content_parts(id);
            let (menu_room, viewport) =
                self.select_menu_paint_room(id, visual.opened, visual.menu_room);
            let fitted = self.select_fitted_options_width(id, visual);
            Some(visual.geometry_from_parts(
                bounds,
                menu_room,
                viewport,
                style,
                style_model,
                node_theme,
                &parts,
                self.chrome_text_measure(id),
                fitted,
            ))
        })
    }
}

#[cfg(test)]
mod tests {
    const MENU_PAD: f32 = nana_ui_core::space::XS;
    const MENU_ITEM_GAP: f32 = nana_ui_core::space::XXS;

    #[test]
    fn only_a_multi_select_dropdown_reserves_the_check_lane() {
        use crate::{Dropdown, DropdownOption, SelectVisual};

        let checkable_of =
            |context: &AppContext, id| match context.world().widget_visual_as::<SelectVisual>(id) {
                Some(visual) => visual.checkable,
                other => panic!("expected a Select visual, got {other:?}"),
            };
        let options = [DropdownOption::new("a", "A"), DropdownOption::new("b", "B")];

        let mut context = AppContext::new();
        // A plain Select never draws checks, so it must not indent its labels.
        let select = context.create_component(document(), sample()).unwrap();
        assert!(!checkable_of(&context, select.stable_id()));

        // Single-select dropdown: still no check column.
        let single = context
            .create_component(
                document(),
                Dropdown::single(Some("a")).options(options.clone()),
            )
            .unwrap();
        assert!(!checkable_of(&context, single.stable_id()));

        // Multi-select reserves the lane even while nothing is checked yet, so
        // labels do not jump sideways on the first check.
        let empty_multi = context
            .create_component(
                document(),
                Dropdown::multiple(Vec::<String>::new()).options(options.clone()),
            )
            .unwrap();
        assert!(checkable_of(&context, empty_multi.stable_id()));

        let checked_multi = context
            .create_component(
                document(),
                Dropdown::multiple(vec!["a".to_string()]).options(options),
            )
            .unwrap();
        assert!(checkable_of(&context, checked_multi.stable_id()));
    }

    fn menu_field(y: f32) -> LayoutBox {
        LayoutBox {
            x: 10.0,
            y,
            width: 120.0,
            height: 32.0,
        }
    }

    fn window(height: f32) -> Option<crate::SelectMenuRoom> {
        window_room(Some(crate::LayoutViewport::new(600.0, height)))
    }

    #[test]
    fn menu_opens_downwards_when_the_viewport_has_room() {
        let field = menu_field(100.0);
        let (y, height) = resolve_menu_vertical(field, 90.0, window(600.0));
        assert_eq!(y, field.y + field.height);
        assert_eq!(height, 90.0);
    }

    #[test]
    fn menu_flips_above_the_field_when_it_would_fall_off_the_bottom() {
        // Field near the bottom edge: 600 - (500 + 32 + gap) leaves < 90px below,
        // while 500px sit above it.
        let field = menu_field(500.0);
        let (y, height) = resolve_menu_vertical(field, 90.0, window(600.0));
        assert_eq!(height, 90.0, "a flipped menu keeps its natural height");
        assert_eq!(y, field.y - 90.0);
        assert!(y >= 0.0, "flipped menu stays inside the viewport");
    }

    #[test]
    fn a_menu_taller_than_both_sides_is_capped_to_the_roomier_one() {
        let field = menu_field(220.0);
        let (y, height) = resolve_menu_vertical(field, 5_000.0, window(300.0));
        // 220px above vs 300-(220+32+gap) below: it opens upwards, capped.
        assert_eq!(y, 0.0);
        assert!(height <= 220.0, "capped to the space above, got {height}");
        assert!(height > 0.0);
    }

    #[test]
    fn a_menu_opens_into_the_room_it_can_be_seen_in() {
        // A card scrolled 400px, its viewport 150..550 of the window: in the
        // field's layout y that is 550..950. The field at 600 has 318px
        // below it in the card and 50 above.
        let room = Some(crate::SelectMenuRoom {
            top: 550.0,
            bottom: 950.0,
            left: 0.0,
            right: 600.0,
        });
        let field = menu_field(600.0);
        let (y, height) = resolve_menu_vertical(field, 200.0, room);
        assert_eq!((y, height), (field.y + field.height, 200.0));
        let (y, height) = resolve_menu_vertical(field, 5_000.0, room);
        assert_eq!((y, height), (632.0, 318.0), "capped to the card's bottom");
        // Near the card's bottom it flips up and stops at the card's top.
        let field = menu_field(900.0);
        let (y, height) = resolve_menu_vertical(field, 5_000.0, room);
        assert_eq!((y, height), (550.0, 350.0));
    }

    #[test]
    fn menu_without_a_laid_out_viewport_keeps_its_downward_placement() {
        let field = menu_field(500.0);
        let (y, height) = resolve_menu_vertical(field, 90.0, None);
        assert_eq!(y, field.y + field.height);
        assert_eq!(height, 90.0);
    }

    #[test]
    fn size_keeps_caller_supplied_style_and_only_rewrites_size_metrics() {
        let mut custom = field_style_for_size(ControlSize::Medium);
        custom.set_background(Some(SemanticColorRole::Selected));
        Arc::make_mut(&mut custom.layout).border_radius = Some(17.0);

        let select = Select::new(Some("a"))
            .style(custom)
            .size(ControlSize::Large);

        // Caller-owned paint and geometry survive `size()`.
        assert_eq!(
            select.style.background_role(),
            Some(SemanticColorRole::Selected)
        );
        assert_eq!(select.style.layout.border_radius, Some(17.0));
        // Metrics that `ControlSize` owns are refreshed as named steps.
        assert_eq!(
            select.style.control_height_step(),
            Some(nana_ui_core::ControlHeight::Exact(ControlSize::Large))
        );
        assert_eq!(
            select.style.control_padding_x_step(),
            Some(ControlSize::Large.into())
        );
    }

    #[test]
    fn background_props_refresh_preserves_open_select_and_keyboard_highlight() {
        let options = [SelectOption::new("a", "A"), SelectOption::new("b", "B")];
        let mut select = Select::new(Some("a")).options(options.clone()).opened(true);
        select.highlight_delta(1);
        crate::ComponentView::reconcile(
            &mut select,
            Select::new(Some("a")).options(options).invalid(true),
        );
        assert!(select.menu.opened);
        assert_eq!(select.menu.highlighted, Some(1));
        assert!(select.invalid);
    }

    #[test]
    fn application_selection_or_options_change_replaces_menu_state() {
        let options = [SelectOption::new("a", "A"), SelectOption::new("b", "B")];
        let mut select = Select::new(Some("a")).options(options.clone()).opened(true);
        crate::ComponentView::reconcile(
            &mut select,
            Select::new(Some("b")).options(options.clone()),
        );
        assert!(!select.menu.opened);
        assert_eq!(select.menu.highlighted, None);
        assert_eq!(select.value.as_deref(), Some("b"));
        select.toggle_open();
        crate::ComponentView::reconcile(
            &mut select,
            Select::new(Some("b")).options([options[1].clone()]),
        );
        assert!(!select.menu.opened);
        assert_eq!(select.menu.highlighted, None);
    }

    #[test]
    fn disabling_or_loading_select_closes_its_open_menu() {
        for loading in [false, true] {
            let mut select = Select::new(Some("a"))
                .options([SelectOption::new("a", "A")])
                .opened(true);
            let next = select.clone().disabled(!loading).loading(loading);
            crate::ComponentView::reconcile(&mut select, next);
            assert!(!select.menu.opened);
            assert_eq!(select.menu.highlighted, None);
        }
    }

    use super::*;
    use crate::DocumentId;
    use crate::framework::AppContext;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn sample() -> Select {
        Select::new(Some("code"))
            .placeholder("Choose view")
            .options([
                SelectOption::new("code", "Code"),
                SelectOption::new("split", "Split").disabled(true),
                SelectOption::new("preview", "Preview"),
            ])
    }

    fn recipe_quads(context: &AppContext, id: StableNodeId) -> Vec<(u64, crate::WidgetQuad)> {
        context
            .world()
            .widget_paint(id)
            .unwrap()
            .ops
            .iter()
            .filter_map(|op| match &op.op {
                crate::WidgetPaintOp::Quad(quad) => Some((op.slot, quad.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_borderless_select_cuts_a_cell_for_its_arrow_and_rings_its_focus() {
        use nana_ui_core::{FocusMark, SelectRecipe, SemanticColorMix, ThemeDefinition};
        let mut context = AppContext::new();
        let select = context.create_component(document(), sample()).unwrap();
        let id = select.stable_id();
        let layout = |context: &mut AppContext| {
            context
                .layout_document(document(), crate::LayoutViewport::new(200.0, 60.0))
                .unwrap();
        };
        layout(&mut context);
        let plain = recipe_quads(&context, id);
        assert_eq!(plain.len(), 4, "the arrow's strokes alone");

        context
            .set_theme_definition(&ThemeDefinition::NANA_LIGHT.with_select(SelectRecipe {
                bordered: false,
                hover_background: Some(SemanticColorMix::role(SemanticColorRole::Hover)),
                handle_divider: Some(SemanticColorMix::role(SemanticColorRole::BorderStrong)),
                focus: FocusMark::Ring,
                ..SelectRecipe::DEFAULT
            }))
            .unwrap();
        layout(&mut context);
        let style = context.world().node_style(id).unwrap();
        assert_eq!(style.border_role(), None);
        assert_eq!(style.interaction.hovered.border, None);
        assert_eq!(
            style.interaction.hovered.background,
            Some(SemanticColorRole::Hover)
        );
        assert_eq!(style.interaction.focused, crate::SemanticPaint::default());
        let bounds = context.world().layout_box(id).unwrap();
        let quads = recipe_quads(&context, id);
        let rule = &quads
            .iter()
            .find(|(slot, _)| *slot == HANDLE_DIVIDER_SLOT)
            .expect("the arrow's rule")
            .1;
        let arrow = &quads.iter().find(|(slot, _)| *slot == 3).unwrap().1.rect;
        let cell = (rule.rect.x + rule.rect.width / 2.0 + bounds.width) / 2.0;
        assert!((arrow.x + arrow.width / 2.0 - cell).abs() < 0.01);
        let label = context
            .world()
            .layout_result(id)
            .unwrap()
            .parts
            .iter()
            .find(|part| part.kind == crate::LayoutPartKind::TextContent)
            .unwrap()
            .bounds;
        assert!(
            label.x + label.width < rule.rect.x,
            "the value keeps clear of the rule"
        );

        let rings = |context: &AppContext| {
            context
                .world()
                .widget_paint(id)
                .unwrap()
                .ops
                .iter()
                .filter(|op| matches!(op.op, crate::WidgetPaintOp::FocusRing { .. }))
                .count()
        };
        assert_eq!(rings(&context), 0);
        context.focus_node(document(), id).unwrap();
        assert_eq!(rings(&context), 1);

        // An error still draws its edge.
        context
            .update_component(select, |select, _| select.invalid = true)
            .unwrap();
        assert_eq!(
            context.world().node_style(id).unwrap().border_role(),
            Some(SemanticColorRole::Danger)
        );
    }

    #[test]
    fn select_projects_closed_field_and_keeps_disabled_options() {
        let mut context = AppContext::new();
        let select = context.create_component(document(), sample()).unwrap();
        let id = select.stable_id();
        assert!(matches!(
            context.world().node(id).unwrap().kind,
            NodeKind::Element { tag } if tag == "select"
        ));
        assert!(matches!(
            context.world().widget_visual_as::<SelectVisual>(id),
            Some(SelectVisual {
                placeholder: false,
                opened: false,
                ..
            })
        ));
        assert_eq!(context.world().text(id), Some("Code"));
        let style = context.world().node_style(id).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::Background));
        assert_eq!(style.border_role(), Some(SemanticColorRole::Border));
        // The field names the radius step; the number is produced at extract
        // against the installed metrics (Issue #101 F1).
        assert_eq!(style.shape_role(), Some(nana_ui_core::ShapeRole::Select));
        assert_eq!(
            context.world().extract_nodes(&[id])[0]
                .source_style
                .layout
                .border_radius,
            Some(nana_ui_core::UI_METRICS.radius_sm)
        );
        let visual = &context
            .world()
            .widget_visual_as::<SelectVisual>(id)
            .expect("select visual")
            .options;
        assert_eq!(visual.len(), 3);
        assert!(visual[1].disabled);
    }

    #[test]
    fn a_hint_goes_with_its_option_into_the_visual_and_the_value() {
        let mut context = AppContext::new();
        let select = context
            .create_component(
                document(),
                Select::new(Some("x")).options([
                    SelectOption::new("x", "头部左右转").hint("FaceAngleX"),
                    SelectOption::new("none", "不绑定").hint(""),
                ]),
            )
            .unwrap();
        let id = select.stable_id();
        let Some(SelectVisual { hint, options, .. }) =
            context.world().widget_visual_as::<SelectVisual>(id)
        else {
            panic!("select visual");
        };
        assert_eq!(hint.as_deref(), Some("FaceAngleX"), "the shown option's");
        assert_eq!(options[0].hint.as_deref(), Some("FaceAngleX"));
        assert_eq!(options[1].hint, None, "an empty hint is none");
        // Said after the label, whether or not the field has room to draw it.
        assert_eq!(
            context.world().accessibility(id).unwrap().value.as_deref(),
            Some("头部左右转 FaceAngleX")
        );
        context
            .update_component(select, |select, _| select.value = Some("none".into()))
            .unwrap();
        assert_eq!(
            context.world().accessibility(id).unwrap().value.as_deref(),
            Some("不绑定")
        );
    }

    #[test]
    fn select_toggle_and_commit_skip_disabled_options() {
        let mut select = sample();
        assert!(select.toggle_open());
        assert!(select.menu.opened);
        assert_eq!(select.menu.highlighted, Some(0));
        assert!(select.highlight_delta(1));
        assert_eq!(select.menu.highlighted, Some(2));
        let changed = select.commit_highlighted().expect("commit preview");
        assert_eq!(changed.value.as_ref(), "preview");
        assert!(!select.menu.opened);
        assert_eq!(select.value.as_deref(), Some("preview"));
        assert!(select.select_index(1).is_none());
    }

    #[test]
    fn inactive_select_does_not_open() {
        let mut select = sample().disabled(true);
        assert!(!select.toggle_open());
        let mut loading = sample().loading(true);
        assert!(!loading.toggle_open());
    }

    #[test]
    fn opened_invalid_select_uses_a_thicker_danger_border() {
        let mut context = AppContext::new();
        let select = context
            .create_component(document(), sample().invalid(true).opened(true))
            .unwrap();
        let style = context.world().node_style(select.stable_id()).unwrap();
        assert_eq!(style.border_role(), Some(SemanticColorRole::Danger));
        assert_eq!(style.layout.border_width, Some(2.0));
        assert!(matches!(
            context
                .world()
                .widget_visual_as::<SelectVisual>(select.stable_id()),
            Some(SelectVisual {
                opened: true,
                invalid: true,
                ..
            })
        ));
    }

    #[test]
    fn select_projects_overlay_css_size_into_world_style() {
        let mut select = sample();
        Arc::make_mut(&mut select.style.layout).overlay_css_size_overrides(
            &nana_ui_core::LayoutStyle {
                height: Some(LengthSpec::Px(48.0)),
                width: Some(LengthSpec::Px(120.0)),
                ..nana_ui_core::LayoutStyle::default()
            },
        );
        let mut context = AppContext::new();
        let select = context.create_component(document(), select).unwrap();
        let layout = context
            .world()
            .node_style(select.stable_id())
            .unwrap()
            .layout
            .as_ref();
        assert_eq!(layout.height, Some(LengthSpec::Px(48.0)));
        assert_eq!(layout.width, Some(LengthSpec::Px(120.0)));
        assert_ne!(
            layout.height,
            Some(LengthSpec::Px(
                ControlSize::Medium.height_in(nana_ui_core::UI_METRICS)
            ))
        );
    }

    #[test]
    fn select_projects_without_css_keeps_control_size() {
        let mut context = AppContext::new();
        let select = context.create_component(document(), sample()).unwrap();
        let style = context.world().node_style(select.stable_id()).unwrap();
        assert_eq!(
            style.control_height_step(),
            Some(nana_ui_core::ControlHeight::Exact(ControlSize::Medium))
        );
        assert_eq!(style.layout.width, Some(LengthSpec::Fill));
        assert_eq!(
            context.world().extract_nodes(&[select.stable_id()])[0]
                .source_style
                .layout
                .height,
            Some(LengthSpec::Px(
                ControlSize::Medium.height_in(nana_ui_core::UI_METRICS)
            ))
        );
    }

    /// One frame the way `RuntimeDocument::flush` runs it: styles, the
    /// scheduled text, layout of what moved, then text again at the boxes
    /// that layout gave it.
    fn frame(context: &mut AppContext, shaper: &mut crate::MeasureTextShaper) {
        let viewport = crate::LayoutViewport::new(600.0, 400.0);
        context.world_mut().observe_text_shaper(shaper);
        for _ in 0..8 {
            let work = context.take_system_work();
            let mut seeds = work.layout_frontier_seeds.clone();
            if !work.is_empty() {
                context.resolve_styles(&work.style).unwrap();
                context.shape_text(&work.text, shaper).unwrap();
            }
            seeds.extend(context.take_layout_frontier_seeds(document()));
            if work.is_empty() && seeds.is_empty() {
                return;
            }
            if !seeds.is_empty() {
                context
                    .layout_document_for_viewport(document(), viewport, &seeds)
                    .unwrap();
                let scope = context.take_last_layout_scope();
                context
                    .shape_text_for_layout_scoped(&scope, shaper)
                    .unwrap();
            }
        }
        panic!("the frame did not settle");
    }

    fn sized_options() -> Vec<SelectOption> {
        vec![
            SelectOption::new("a", "A"),
            SelectOption::new("long", "A much longer option"),
            SelectOption::new("b", "B"),
        ]
    }

    fn shrink(mut select: Select) -> Select {
        Arc::make_mut(&mut select.style.layout).width = Some(LengthSpec::Shrink);
        select
    }

    /// `selects` stacked in a 400px column that does not stretch them.
    fn stacked(
        selects: Vec<Select>,
    ) -> (
        AppContext,
        Vec<crate::Entity<Select>>,
        crate::MeasureTextShaper,
    ) {
        use crate::Stack;

        let mut context = AppContext::new();
        let page = context
            .create_component(
                document(),
                Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(400.0));
                    layout.align_items = nana_ui_core::AlignSpec::Start;
                }),
            )
            .unwrap();
        let ids = selects
            .into_iter()
            .map(|select| {
                let select = context.create_component(document(), select).unwrap();
                context.append_child(page, select).unwrap();
                select
            })
            .collect();
        let mut shaper = crate::MeasureTextShaper;
        frame(&mut context, &mut shaper);
        (context, ids, shaper)
    }

    fn width(context: &AppContext, select: crate::Entity<Select>) -> f32 {
        context
            .world()
            .layout_box(select.stable_id())
            .unwrap()
            .width
    }

    #[test]
    fn a_select_that_fits_its_options_holds_the_widest_and_its_arrow() {
        let (context, selects, _) = stacked(vec![
            shrink(
                Select::new(Some("a"))
                    .options(sized_options())
                    .fit_options(true),
            ),
            // Showing the widest option: the width the fitted one sizes to.
            shrink(Select::new(Some("long")).options(sized_options())),
            shrink(Select::new(Some("a")).options(sized_options())),
            Select::new(Some("a"))
                .options(sized_options())
                .fit_options(true),
        ]);
        let widest = width(&context, selects[1]);
        assert_eq!(width(&context, selects[0]), widest + HANDLE_WIDTH);
        // Without it a content-sized select is as wide as what it shows.
        assert!(width(&context, selects[2]) < widest);
        // An explicit width still decides: the default one fills the row.
        assert_eq!(width(&context, selects[3]), 400.0);
        // The label holds the widest option; the arrow is beside it.
        let widest_label = context
            .world()
            .text_metrics(selects[1].stable_id())
            .unwrap()
            .width;
        let Some(SelectGeometry { label, handle, .. }) =
            context.world().select_geometry(selects[0].stable_id())
        else {
            panic!("select geometry");
        };
        assert_eq!(label.bounds.width, widest_label);
        assert_eq!(handle.width, HANDLE_WIDTH);
        assert_eq!(handle.x, label.bounds.x + label.bounds.width);
    }

    #[test]
    fn a_hint_drawn_as_a_tag_is_a_filled_pill_at_the_row_end() {
        let mut context = AppContext::new();
        let dropdown = context
            .create_component(
                document(),
                crate::SearchDropdown::new(None::<&str>)
                    .options([
                        crate::SearchDropdownOption::new("cam", "Camera")
                            .hint("virtual")
                            .hint_fill(SemanticColorRole::BorderSoft),
                        crate::SearchDropdownOption::new("plain", "Camera").hint("virtual"),
                    ])
                    .opened(true),
            )
            .unwrap();
        frame(&mut context, &mut crate::MeasureTextShaper);
        let geometry = context
            .world()
            .select_geometry(dropdown.stable_id())
            .expect("select geometry");
        let menu = geometry.menu.as_ref().expect("an open menu");
        let (tagged, plain) = (&menu.options[0], &menu.options[1]);
        let (pill, color) = tagged.hint_fill.expect("a tag");
        let text = tagged.hint.as_ref().expect("its text").bounds;
        let plain_text = plain.hint.as_ref().expect("a plain hint").bounds;
        assert_eq!(plain.hint_fill, None);
        assert!(color[3] > 0.0);
        // The pill ends where a plain hint does; its text is inset inside it.
        assert_eq!(pill.x + pill.width, plain_text.x + plain_text.width);
        assert!(text.x > pill.x && text.x + text.width < pill.x + pill.width);
        assert!((text.width - plain_text.width).abs() < 0.5);
        assert!(pill.height < tagged.bounds.height);
        assert!(tagged.label.bounds.x + tagged.label.bounds.width <= pill.x);
    }

    #[test]
    fn a_hint_follows_the_field_label_and_ends_its_menu_row_quieter() {
        let mut narrow = Select::new(Some("x")).options([
            SelectOption::new("x", "Head").hint("FaceAngleX"),
            SelectOption::new("y", "Tilt"),
        ]);
        Arc::make_mut(&mut narrow.style.layout).width = Some(LengthSpec::Px(72.0));
        let (context, selects, _) = stacked(vec![
            Select::new(Some("x"))
                .options([
                    SelectOption::new("x", "Head").hint("FaceAngleX"),
                    SelectOption::new("y", "Tilt"),
                ])
                .opened(true),
            narrow,
        ]);
        let muted = Some(nana_ui_core::SemanticPalette::dark().muted.as_rgba_array());
        let Some(SelectGeometry {
            label, hint, menu, ..
        }) = context.world().select_geometry(selects[0].stable_id())
        else {
            panic!("select geometry");
        };
        let hint = hint
            .as_ref()
            .expect("the field draws the shown option's hint");
        assert!(
            label.bounds.x + label.bounds.width < hint.bounds.x,
            "after its label"
        );
        assert!(hint.font_size < label.font_size, "a step smaller");
        assert_eq!(hint.color, muted.map(Into::into));
        let menu = menu.as_ref().expect("an open select draws its menu");
        let row = &menu.options[0];
        let row_hint = row.hint.as_ref().expect("a row with room draws its hint");
        assert!(row.label.bounds.x + row.label.bounds.width < row_hint.bounds.x);
        assert!(row_hint.bounds.x + row_hint.bounds.width <= row.bounds.x + row.bounds.width);
        assert_eq!(row_hint.color, muted.map(Into::into));
        assert_eq!(
            &*row.label.content, "Head",
            "the label no longer carries it"
        );
        assert!(menu.options[1].hint.is_none());
        // A field with no room left for the hint leaves it out.
        let Some(SelectGeometry { hint, .. }) =
            context.world().select_geometry(selects[1].stable_id())
        else {
            panic!("select geometry");
        };
        assert!(hint.is_none());
    }

    #[test]
    fn a_select_that_fits_its_options_follows_them_and_not_its_value() {
        let (mut context, selects, mut shaper) = stacked(vec![shrink(
            Select::new(Some("a"))
                .options(sized_options())
                .fit_options(true),
        )]);
        let select = selects[0];
        let fitted = width(&context, select);
        // One character of the shaper's text is one em: what "A" measures.
        let em = context
            .world()
            .text_metrics(select.stable_id())
            .unwrap()
            .width;
        for value in ["b", "long", "a"] {
            context
                .update_component(select, |select, _| select.value = Some(value.into()))
                .unwrap();
            frame(&mut context, &mut shaper);
            assert_eq!(width(&context, select), fitted, "showing {value}");
        }
        // Six characters longer than the widest option so far.
        let mut longer = sized_options();
        longer.push(SelectOption::new("longer", "An even much longer option"));
        context
            .update_component(select, |select, _| select.options = longer)
            .unwrap();
        frame(&mut context, &mut shaper);
        assert_eq!(width(&context, select), fitted + 6.0 * em);
        context
            .update_component(select, |select, _| select.options = sized_options())
            .unwrap();
        frame(&mut context, &mut shaper);
        assert_eq!(width(&context, select), fitted);
        // Off again: as wide as "A", the arrow no longer reserved.
        context
            .update_component(select, |select, _| select.fit_options = false)
            .unwrap();
        frame(&mut context, &mut shaper);
        let plain = width(&context, select);
        assert_eq!(plain, fitted - 19.0 * em - HANDLE_WIDTH);
        context
            .update_component(select, |select, _| select.fit_options = true)
            .unwrap();
        frame(&mut context, &mut shaper);
        assert_eq!(width(&context, select), fitted);
        // Showing the widest option, only the arrow is the difference.
        context
            .update_component(select, |select, _| {
                select.value = Some("long".into());
                select.fit_options = false;
            })
            .unwrap();
        frame(&mut context, &mut shaper);
        assert_eq!(width(&context, select), fitted - HANDLE_WIDTH);
        context
            .update_component(select, |select, _| select.fit_options = true)
            .unwrap();
        frame(&mut context, &mut shaper);
        assert_eq!(width(&context, select), fitted);
    }

    #[test]
    fn placeholder_is_used_when_no_value_matches() {
        let select = Select::new(None::<Arc<str>>)
            .placeholder("Choose view")
            .options([SelectOption::new("code", "Code")]);
        let (label, placeholder) = select.display_label();
        assert_eq!(label.as_ref(), "Choose view");
        assert!(placeholder);
    }

    /// `count` options, `v{n}` labelled `Option {n}`.
    /// `select` 128px wide at the right end of a `width` column, which clips
    /// what it holds when `clip`, opened once laid out.
    fn at_the_right_end(
        select: Select,
        width: f32,
        clip: bool,
    ) -> (AppContext, crate::Entity<Select>) {
        use crate::Stack;

        let mut select = select;
        Arc::make_mut(&mut select.style.layout).width = Some(LengthSpec::Px(128.0));
        let mut context = AppContext::new();
        let page = context
            .create_component(
                document(),
                Stack::column(0.0).with_layout(|layout| {
                    layout.width = Some(LengthSpec::Px(width));
                    layout.align_items = nana_ui_core::AlignSpec::End;
                    if clip {
                        layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
                        layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
                    }
                }),
            )
            .unwrap();
        let select = context.create_component(document(), select).unwrap();
        context.append_child(page, select).unwrap();
        frame(&mut context, &mut crate::MeasureTextShaper);
        assert!(context.toggle_select(select).unwrap());
        frame(&mut context, &mut crate::MeasureTextShaper);
        (context, select)
    }

    fn fitted(label: &str) -> Select {
        Select::new(Some("a"))
            .options([
                SelectOption::new("a", "A"),
                SelectOption::new("long", label),
            ])
            .fit_options(true)
    }

    #[test]
    fn a_fitted_menu_holds_its_widest_option_inside_the_window() {
        let label = "A much longer option than the field";
        let (context, select) = at_the_right_end(fitted(label), 600.0, false);
        let field = context.world().layout_box(select.stable_id()).unwrap();
        assert_eq!((field.x, field.width), (472.0, 128.0));
        let menu = open_menu(&context, select);
        assert!(menu.surface.width > field.width, "wider than its field");
        // It would run past the window's right edge from the field's x, so it
        // moves left until it ends there.
        assert_eq!(menu.surface.x + menu.surface.width, 600.0);
        assert!(menu.surface.x < field.x);
        let widest = context
            .world()
            .text_natural_width(select.stable_id())
            .unwrap();
        let row = &menu.options[1];
        assert_eq!(&*row.label.content, label);
        assert!(row.label.bounds.width >= widest, "the label is not cut");
        assert_eq!(row.label.bounds.width, menu.options[0].label.bounds.width);
        // The pointer meets the rows where they are drawn, left of the field.
        let (x, y) = centre(row.bounds);
        assert!(x < field.x);
        assert_eq!(select_option_at(&menu, x, y), Some(1));

        // An option wider than the window: the menu is the window's width.
        let (context, select) = at_the_right_end(fitted(&"Long option ".repeat(100)), 600.0, false);
        let menu = open_menu(&context, select);
        assert_eq!((menu.surface.x, menu.surface.width), (0.0, 600.0));

        // Without `fit_options` the menu is its field's width.
        let mut plain = fitted(label);
        plain.fit_options = false;
        let (context, select) = at_the_right_end(plain, 600.0, false);
        let menu = open_menu(&context, select);
        assert_eq!((menu.surface.x, menu.surface.width), (472.0, 128.0));
    }

    #[test]
    fn a_fitted_menu_stays_inside_the_box_that_clips_its_field() {
        let label = "A much longer option than the field";
        let (context, select) = at_the_right_end(fitted(label), 300.0, true);
        let field = context.world().layout_box(select.stable_id()).unwrap();
        assert_eq!(field.x + field.width, 300.0);
        let menu = open_menu(&context, select);
        assert!(menu.surface.width > field.width);
        assert_eq!(menu.surface.x + menu.surface.width, 300.0);

        let (context, select) = at_the_right_end(fitted(&"Long option ".repeat(100)), 300.0, true);
        let menu = open_menu(&context, select);
        assert_eq!((menu.surface.x, menu.surface.width), (0.0, 300.0));
    }

    #[test]
    fn a_menu_wider_than_its_field_moves_left_only_as_far_as_its_room_needs() {
        let bounds = crate::SelectMenuRoom {
            top: 0.0,
            bottom: 400.0,
            left: 100.0,
            right: 400.0,
        };
        let room = Some(bounds);
        let field = LayoutBox {
            x: 300.0,
            y: 0.0,
            width: 80.0,
            height: 32.0,
        };
        // Its field's own box unless its options ask for more.
        assert_eq!(resolve_menu_horizontal(field, None, room), (300.0, 80.0));
        assert_eq!(
            resolve_menu_horizontal(field, Some(60.0), room),
            (300.0, 80.0)
        );
        // From the field's x while it fits, else ending at the room's right.
        let left = LayoutBox { x: 120.0, ..field };
        assert_eq!(
            resolve_menu_horizontal(left, Some(200.0), room),
            (120.0, 200.0)
        );
        assert_eq!(
            resolve_menu_horizontal(field, Some(250.0), room),
            (150.0, 250.0)
        );
        // No wider than the room, and never narrower than the field.
        assert_eq!(
            resolve_menu_horizontal(field, Some(500.0), room),
            (100.0, 300.0)
        );
        let narrow = Some(crate::SelectMenuRoom {
            left: 320.0,
            right: 380.0,
            ..bounds
        });
        assert_eq!(
            resolve_menu_horizontal(field, Some(500.0), narrow),
            (300.0, 80.0)
        );
        // Before a layout gives it a room it keeps the field's x.
        assert_eq!(
            resolve_menu_horizontal(field, Some(250.0), None),
            (300.0, 250.0)
        );
    }

    /// Every [`SelectToggled`] `select` sends from now on, as `open`.
    fn heard_toggles(
        context: &mut AppContext,
        select: crate::Entity<Select>,
    ) -> Arc<std::sync::Mutex<Vec<bool>>> {
        let heard = Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = Arc::clone(&heard);
        context
            .on(select, move |_, event: &SelectToggled, _| {
                sink.lock().unwrap().push(event.open);
            })
            .unwrap();
        heard
    }

    fn key(context: &mut AppContext, key: &'static str) {
        use nana_ui_input::{KeyInput, KeyState};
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

    fn click(context: &mut AppContext, (x, y): (f32, f32)) {
        use nana_ui_input::{InputPayload, PointerInput, PointerPhase};
        let mut input = crate::HeadlessInput::bind(context, document());
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            input
                .route(
                    context,
                    InputPayload::Pointer(PointerInput::mouse(phase, x, y)),
                )
                .unwrap();
        }
    }

    #[test]
    fn the_menu_reports_each_open_and_close_once_whichever_path_closes_it() {
        let options = || {
            [
                SelectOption::new("a", "Alpha"),
                SelectOption::new("b", "Beta"),
                SelectOption::new("c", "Gamma"),
            ]
        };
        let (mut context, selects, mut shaper) = stacked(vec![
            Select::new(Some("a")).options(options()),
            Select::new(Some("a")).options(options()),
        ]);
        let (select, id) = (selects[0], selects[0].stable_id());
        let heard = heard_toggles(&mut context, select);
        let take = || std::mem::take(&mut *heard.lock().unwrap());
        let open = |context: &mut AppContext, shaper: &mut crate::MeasureTextShaper| {
            context.focus_node(document(), id).unwrap();
            assert!(context.toggle_select(select).unwrap());
            frame(context, shaper);
        };
        let opened =
            |context: &AppContext| context.read(select, |select| select.menu.opened).unwrap();

        // The field opens and closes it; asking again for what it is sends
        // nothing.
        open(&mut context, &mut shaper);
        assert!(!context.set_select_opened(select, true).unwrap());
        assert!(context.toggle_select(select).unwrap());
        assert!(!context.set_select_opened(select, false).unwrap());
        assert_eq!(take(), [true, false]);

        // Choosing an option, then the one the field already shows: both close
        // it and are the press handled.
        for _ in 0..2 {
            open(&mut context, &mut shaper);
            let (x, y) = centre(open_menu(&context, select).options[1].bounds);
            assert!(context.activate_select_at(select, x, y).unwrap());
            assert_eq!(take(), [true, false]);
        }
        // Enter commits the highlighted option, the one shown.
        open(&mut context, &mut shaper);
        assert!(context.commit_focused_select(document()).unwrap());
        assert_eq!(take(), [true, false]);

        // Escape, from the keyboard; once closed it has nothing to close.
        open(&mut context, &mut shaper);
        key(&mut context, "Escape");
        assert!(!opened(&context));
        assert!(!context.dismiss_focused_field_options(document()).unwrap());
        assert_eq!(take(), [true, false]);

        // A press elsewhere in the window.
        open(&mut context, &mut shaper);
        click(&mut context, (580.0, 380.0));
        assert!(!opened(&context));
        assert_eq!(take(), [true, false]);

        // Focus leaving the field, by Tab or by the application.
        open(&mut context, &mut shaper);
        key(&mut context, "Tab");
        assert_eq!(
            context.world().focused(document()),
            Some(selects[1].stable_id())
        );
        assert!(!opened(&context));
        open(&mut context, &mut shaper);
        context
            .focus_node(document(), selects[1].stable_id())
            .unwrap();
        assert!(!opened(&context));
        assert_eq!(take(), [true, false, true, false]);

        // A refresh with the same props keeps it open and sends nothing; one
        // that removes an option, or disables the field, closes it. The
        // application builds its props afresh, closed.
        open(&mut context, &mut shaper);
        let value = context.read(select, |select| select.value.clone()).unwrap();
        let props = Select::new(value).options(options());
        context.set_component(select, props.clone()).unwrap();
        assert!(opened(&context));
        assert_eq!(take(), [true]);
        let mut fewer = props.clone();
        fewer.options.pop();
        context.set_component(select, fewer.clone()).unwrap();
        assert!(!opened(&context));
        assert_eq!(take(), [false]);
        open(&mut context, &mut shaper);
        context
            .set_component(select, fewer.clone().disabled(true))
            .unwrap();
        context.set_component(select, fewer.clone()).unwrap();
        assert_eq!(take(), [true, false], "re-enabled, it stays closed");

        // An application write that disables it hides the menu; enabling it
        // again shows the menu it left open.
        open(&mut context, &mut shaper);
        context
            .update_component(select, |select, _| select.loading = true)
            .unwrap();
        context
            .update_component(select, |select, _| select.loading = false)
            .unwrap();
        assert_eq!(take(), [true, false, true]);
    }

    fn long_options(count: usize) -> Vec<SelectOption> {
        (0..count)
            .map(|n| SelectOption::new(format!("v{n}"), format!("Option {n}")))
            .collect()
    }

    fn open_menu(context: &AppContext, select: crate::Entity<Select>) -> SelectMenuGeometry {
        match context.world().select_geometry(select.stable_id()) {
            Some(SelectGeometry {
                menu: Some(menu), ..
            }) => menu,
            other => panic!("expected an open select menu, got {other:?}"),
        }
    }

    fn centre(bounds: LayoutBox) -> (f32, f32) {
        (
            bounds.x + bounds.width / 2.0,
            bounds.y + bounds.height / 2.0,
        )
    }

    /// Whether the menu draws `row` whole, clear of its top and bottom
    /// padding.
    fn shows_whole(menu: &SelectMenuGeometry, row: usize) -> bool {
        let bounds = menu.options[row].bounds;
        bounds.y >= menu.surface.y + MENU_PAD
            && bounds.y + bounds.height <= menu.surface.y + menu.surface.height - MENU_PAD
    }

    #[test]
    fn a_menu_taller_than_its_room_scrolls_its_rows_inside_the_surface() {
        // The field sits at the top of a 400px window; 40 rows need 1366px.
        let (context, selects, _) = stacked(vec![
            Select::new(Some("v30"))
                .options(long_options(40))
                .opened(true),
        ]);
        let menu = open_menu(&context, selects[0]);
        let surface = menu.surface;
        assert_eq!(
            surface.y + surface.height,
            400.0,
            "capped to the room below"
        );
        assert_eq!(
            menu.viewport,
            LayoutBox {
                x: surface.x + MENU_BORDER,
                y: surface.y + MENU_BORDER,
                width: surface.width - MENU_BORDER * 2.0,
                height: surface.height - MENU_BORDER * 2.0,
            }
        );
        let pitch = ControlSize::Medium.height_in(nana_ui_core::UI_METRICS) + MENU_ITEM_GAP;
        assert_eq!(
            menu.max_scroll,
            MENU_PAD * 2.0 + 40.0 * pitch - MENU_ITEM_GAP - surface.height
        );
        // Rows keep their places in the list and move together by the offset.
        for (row, option) in menu.options.iter().enumerate() {
            assert_eq!(
                option.bounds.y,
                surface.y + MENU_PAD + row as f32 * pitch - menu.scroll
            );
        }
        // It opens on the option the field shows, in the middle of the rows.
        assert!(shows_whole(&menu, 30));
        let middle = menu.viewport.y + menu.viewport.height / 2.0;
        assert!((centre(menu.options[30].bounds).1 - middle).abs() < 1.0);
        // A bar stands beside the rows, which end where its lane starts.
        let bar = menu.scrollbar.expect("rows that overflow get a bar");
        assert!(bar.lane.x + bar.lane.width <= menu.viewport.x + menu.viewport.width);
        assert!(bar.lane.y >= menu.viewport.y);
        assert!(bar.lane.y + bar.lane.height <= menu.viewport.y + menu.viewport.height);
        assert!(
            menu.options
                .iter()
                .all(|option| option.bounds.x + option.bounds.width <= bar.lane.x)
        );
        assert_eq!(bar.min_offset, 0.0);
        assert_eq!(bar.max_offset, menu.max_scroll);
        // The pointer meets what is drawn: the shown row, not one scrolled
        // out of sight, not the part of a row the edge cuts off, not the lane.
        let (x, y) = centre(menu.options[30].bounds);
        assert_eq!(select_option_at(&menu, x, y), Some(30));
        let below = menu.options[39].bounds;
        assert!(below.y >= menu.viewport.y + menu.viewport.height);
        assert_eq!(select_option_at(&menu, x, centre(below).1), None);
        let edge = menu.viewport.y + menu.viewport.height;
        let cut = menu
            .options
            .iter()
            .position(|option| {
                option.bounds.y < edge && option.bounds.y + option.bounds.height > edge
            })
            .expect("a row runs past the bottom edge");
        assert_eq!(select_option_at(&menu, x, edge - 1.0), Some(cut));
        assert_eq!(select_option_at(&menu, x, edge + 0.5), None);
        let (lane_x, lane_y) = centre(bar.lane);
        assert_eq!(select_option_at(&menu, lane_x, lane_y), None);
    }

    #[test]
    fn a_menu_that_holds_its_rows_does_not_scroll_or_show_a_bar() {
        let (context, selects, _) = stacked(vec![
            Select::new(Some("v2"))
                .options(long_options(4))
                .opened(true),
        ]);
        let menu = open_menu(&context, selects[0]);
        assert_eq!((menu.scroll, menu.max_scroll), (0.0, 0.0));
        assert!(menu.scrollbar.is_none());
        let first = menu.options[0].bounds;
        assert_eq!(first.y, menu.surface.y + MENU_PAD);
        assert_eq!(first.width, menu.surface.width - MENU_PAD * 2.0);
    }

    #[test]
    fn arrow_keys_scroll_the_highlighted_row_into_view() {
        let (mut context, selects, _) = stacked(vec![
            Select::new(Some("v0"))
                .options(long_options(40))
                .opened(true),
        ]);
        let select = selects[0];
        assert!(context.focus_node(document(), select.stable_id()).unwrap());
        let top = open_menu(&context, select);
        assert_eq!(top.scroll, 0.0);
        // Down past the bottom edge and on round to the first option again.
        for step in 1..=40 {
            assert!(context.adjust_focused_select(document(), 1).unwrap());
            let row = step % 40;
            assert_eq!(
                context
                    .read(select, |select| select.menu.highlighted)
                    .unwrap(),
                Some(row)
            );
            let menu = open_menu(&context, select);
            assert!(
                shows_whole(&menu, row),
                "row {row} at {:?}",
                menu.options[row].bounds
            );
            if row > 0 && menu.scroll > 0.0 {
                // Only as far as it has to: the row comes in at the bottom.
                let bounds = menu.options[row].bounds;
                let bottom = menu.surface.y + menu.surface.height - MENU_PAD;
                assert!(
                    (bounds.y + bounds.height - bottom).abs() < 0.01,
                    "row {row} ends at {} not {bottom}",
                    bounds.y + bounds.height
                );
            }
        }
        assert_eq!(open_menu(&context, select).scroll, 0.0);
        // Up from the first wraps to the last, at the end of the list.
        assert!(context.adjust_focused_select(document(), -1).unwrap());
        let menu = open_menu(&context, select);
        assert_eq!(menu.scroll, menu.max_scroll);
        assert!(shows_whole(&menu, 39));
        // Back up a row it already shows does not move the rows.
        assert!(context.adjust_focused_select(document(), -1).unwrap());
        assert_eq!(open_menu(&context, select).scroll, menu.max_scroll);
    }

    #[test]
    fn reopening_or_refreshing_keeps_the_scroll_only_while_the_menu_stays_open() {
        let mut select = Select::new(Some("v0"))
            .options(long_options(40))
            .opened(true);
        select.menu.scroll.offset = Some(120.0);
        // A refresh of unrelated props keeps the interaction's scroll.
        crate::ComponentView::reconcile(
            &mut select,
            Select::new(Some("v0"))
                .options(long_options(40))
                .invalid(true),
        );
        assert_eq!(select.menu.scroll.offset, Some(120.0));
        // Closing forgets it, so the next opening shows the chosen option.
        select.close();
        assert_eq!(select.menu.scroll, SelectMenuScroll::default());
        assert!(select.toggle_open());
        assert_eq!(select.menu.scroll, SelectMenuScroll::default());
    }

    #[test]
    fn an_option_picture_fronts_its_label_in_the_menu_and_in_the_field() {
        let options = vec![
            SelectOption::new("a", "Alice").image("thumb.alice"),
            SelectOption::new("b", "Bob"),
            SelectOption::new("c", "Carol").image(""),
        ];
        let plain: Vec<_> = options
            .iter()
            .cloned()
            .map(|mut option| {
                option.image = None;
                option
            })
            .collect();
        let (context, selects, _) = stacked(vec![
            Select::new(Some("a")).options(options.clone()).opened(true),
            Select::new(Some("b")).options(options.clone()),
            Select::new(Some("b")).options(plain),
            Select::new(Some("c")).options(options),
        ]);
        let extent = image_size(ControlSize::Medium);
        let field = |index: usize| match context.world().select_geometry(selects[index].stable_id())
        {
            Some(SelectGeometry { label, image, .. }) => (label.bounds, image),
            other => panic!("expected a select, got {other:?}"),
        };
        let frame = |index: usize| {
            context
                .world()
                .layout_box(selects[index].stable_id())
                .unwrap()
        };

        // The menu: a row with a picture fronts its label with it; a row
        // without one keeps its label at the lane's start; an empty slot
        // keeps the circle.
        let menu = open_menu(&context, selects[0]);
        let lane = menu.options[1].label.bounds.x;
        assert_eq!(menu.options[1].image, None);
        let image = menu.options[0].image.clone().expect("picture");
        assert_eq!(image.resource.as_str(), "thumb.alice");
        assert_eq!(image.bounds.x, lane);
        assert_eq!((image.bounds.width, image.bounds.height), (extent, extent));
        assert_eq!(
            image.bounds.y + extent / 2.0,
            menu.options[0].bounds.y + menu.options[0].bounds.height / 2.0
        );
        assert_eq!(menu.options[0].label.bounds.x, lane + extent + IMAGE_GAP);
        let empty = menu.options[2].image.clone().expect("placeholder");
        assert!(empty.resource.is_empty());
        assert_eq!(
            menu.options[2].label.bounds.x,
            menu.options[0].label.bounds.x
        );

        // The closed field shows the picture of the option it shows.
        let (label, image) = field(0);
        let image = image.expect("the shown option's picture");
        assert_eq!(image.resource.as_str(), "thumb.alice");
        assert_eq!((image.bounds.width, image.bounds.height), (extent, extent));
        assert_eq!(label.x, image.bounds.x + extent + IMAGE_GAP);
        let (bob_label, bob_image) = field(1);
        assert_eq!(bob_image, None, "Bob has no picture");
        let (plain_label, plain_image) = field(2);
        assert_eq!(plain_image, None);
        assert_eq!(
            bob_label.x - frame(1).x,
            plain_label.x - frame(2).x,
            "a field without a picture lays out as before"
        );
        assert_eq!(image.bounds.x - frame(0).x, plain_label.x - frame(2).x);
        let (carol_label, carol_image) = field(3);
        assert!(carol_image.expect("placeholder").resource.is_empty());
        assert_eq!(carol_label.x - frame(3).x, label.x - frame(0).x);
    }
}
