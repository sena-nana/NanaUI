//! Single- and multiple-value field sharing the Select surface and menu.

use std::sync::Arc;

use nana_ui_core::{ControlSize, DropdownEvent, DropdownSelection};

use crate::select::{menu_option_label, select_option_at};
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, InteractionState,
    MutationQueue, NodeKind, NodeStyle, SelectMenuScroll, SelectOptionData, SelectVisual,
    SemanticPaint, StableNodeId, TextContent, UiWorld,
};

/// Option identity stays application-owned. Disabled options remain visible.
#[derive(Debug, Clone, PartialEq)]
pub struct DropdownOption {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub content: Option<Arc<crate::InlineContent>>,
    pub hint: Option<Arc<str>>,
    pub disabled: bool,
}

impl DropdownOption {
    pub fn new(value: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            content: None,
            hint: None,
            disabled: false,
        }
    }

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

    fn menu_label(&self) -> Arc<str> {
        menu_option_label(&SelectOptionData {
            key: None,
            label: Arc::clone(&self.label),
            content: self.content.clone(),
            hint: self.hint.clone(),
            disabled: self.disabled,
            checked: false,
            icon: None,
            image: None,
            accessible_name: None,
            mark: crate::MenuItemMark::Command,
        })
    }
}

/// Single- or multiple-value field. Disabled options stay visible.
#[derive(Debug, Clone, PartialEq)]
pub struct Dropdown {
    pub selection: DropdownSelection<Arc<str>>,
    pub options: Vec<DropdownOption>,
    pub placeholder: Option<Arc<str>>,
    /// Spoken name in place of the visible one (`aria-label`): for a control
    /// drawn without text, or several sharing one visible word. `None` keeps
    /// the shown value as the name.
    pub accessible_name: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    pub size: ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub invalid: bool,
    pub opened: bool,
    pub highlighted: Option<usize>,
    /// How the open menu is scrolled. See [`SelectMenuScroll`].
    pub menu_scroll: SelectMenuScroll,
    /// Resting field has no fill and no border, like a toolbar picker. Hover
    /// and the open state still wash it so the hit target stays visible.
    pub bare_trigger: bool,
    /// Size intrinsic (`Shrink`) triggers to fit the options and trailing chevron
    /// rather than truncating at the label width alone.
    pub fit_options: bool,
    /// Visual mounting scope for the open dropdown menu (defaults to
    /// [`nana_ui_core::OverlayMount::NearestModal`]). The closed field
    /// remains inside its ancestor chain.
    pub overlay_mount: nana_ui_core::OverlayMount,
    pub style: NodeStyle,
}

impl Dropdown {
    /// Replaces the node style wholesale.
    ///
    /// Builders that derive layout from other props (such as `size`) overwrite
    /// only the fields they own, so call those after this one.
    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
    pub fn single(value: Option<impl Into<Arc<str>>>) -> Self {
        Self::new(DropdownSelection::Single(value.map(Into::into)))
    }

    pub fn multiple(values: impl IntoIterator<Item = impl Into<Arc<str>>>) -> Self {
        Self::new(DropdownSelection::Multiple(
            values.into_iter().map(Into::into).collect(),
        ))
    }

    fn new(selection: DropdownSelection<Arc<str>>) -> Self {
        Self {
            selection,
            options: Vec::new(),
            placeholder: None,
            accessible_name: None,
            accessible_description: None,
            size: ControlSize::Medium,
            disabled: false,
            loading: false,
            invalid: false,
            opened: false,
            highlighted: None,
            menu_scroll: SelectMenuScroll::default(),
            bare_trigger: false,
            fit_options: false,
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            style: crate::select::field_style_for_size(ControlSize::Medium),
        }
    }

    /// See [`Self::accessible_name`](field@Self::accessible_name); an empty
    /// name is none.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    /// See [`Self::accessible_description`](field@Self::accessible_description);
    /// an empty description is none.
    pub fn accessible_description(mut self, description: impl Into<Arc<str>>) -> Self {
        let description = description.into();
        self.accessible_description = (!description.is_empty()).then_some(description);
        self
    }

    pub fn options(mut self, options: impl IntoIterator<Item = DropdownOption>) -> Self {
        self.options = options.into_iter().collect();
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        let placeholder = placeholder.into();
        self.placeholder = (!placeholder.is_empty()).then_some(placeholder);
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        crate::select::apply_field_size(&mut self.style, size);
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

    /// Drop the field's resting fill and border. Hover and the open state
    /// still wash it; the option list is unchanged.
    pub fn bare_trigger(mut self, bare: bool) -> Self {
        self.bare_trigger = bare;
        self
    }

    /// Size intrinsic (`Shrink`) triggers to fit option labels and the dropdown
    /// chevron without clipping.
    pub fn fit_options(mut self, fit: bool) -> Self {
        self.fit_options = fit;
        self
    }

    /// Set where the open dropdown menu mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    pub fn opened(mut self, opened: bool) -> Self {
        self.opened = opened;
        if opened {
            self.highlighted = self.selected_index().or_else(|| self.first_enabled());
        } else {
            self.highlighted = None;
        }
        self.menu_scroll = SelectMenuScroll::default();
        self
    }

    pub fn inactive(&self) -> bool {
        self.disabled || self.loading
    }

    pub fn is_multiple(&self) -> bool {
        matches!(self.selection, DropdownSelection::Multiple(_))
    }

    pub fn selected_index(&self) -> Option<usize> {
        match &self.selection {
            DropdownSelection::Single(value) => {
                let value = value.as_ref()?;
                self.options
                    .iter()
                    .position(|option| &option.value == value)
            }
            DropdownSelection::Multiple(values) => values.first().and_then(|value| {
                self.options
                    .iter()
                    .position(|option| &option.value == value)
            }),
        }
    }

    pub fn display_label(&self) -> (Arc<str>, bool) {
        match &self.selection {
            DropdownSelection::Single(value) => {
                if let Some(index) = value.as_ref().and_then(|value| {
                    self.options
                        .iter()
                        .position(|option| &option.value == value)
                }) {
                    return (self.options[index].menu_label(), false);
                }
            }
            DropdownSelection::Multiple(values) => {
                if !values.is_empty() {
                    return (Arc::from(multiple_label(values, &self.options)), false);
                }
            }
        }
        (
            self.placeholder.clone().unwrap_or_else(|| Arc::from("")),
            true,
        )
    }

    pub fn toggle_open(&mut self) -> Option<DropdownEvent<Arc<str>>> {
        if self.inactive() {
            return None;
        }
        self.opened = !self.opened;
        self.menu_scroll = SelectMenuScroll::default();
        if self.opened {
            self.highlighted = self.selected_index().or_else(|| self.first_enabled());
            Some(DropdownEvent::Opened)
        } else {
            self.highlighted = None;
            Some(DropdownEvent::Closed)
        }
    }

    pub fn close(&mut self) -> Option<DropdownEvent<Arc<str>>> {
        if !self.opened {
            return None;
        }
        self.opened = false;
        self.highlighted = None;
        self.menu_scroll = SelectMenuScroll::default();
        Some(DropdownEvent::Closed)
    }

    pub fn highlight_delta(&mut self, delta: i32) -> bool {
        if self.inactive() || !self.opened || self.options.is_empty() {
            return false;
        }
        let enabled = self
            .options
            .iter()
            .enumerate()
            .filter(|(_, option)| !option.disabled)
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        if enabled.is_empty() {
            return false;
        }
        let current = self
            .highlighted
            .and_then(|index| enabled.iter().position(|candidate| *candidate == index));
        let next = match current {
            Some(index) => {
                let len = enabled.len() as i32;
                enabled[((index as i32 + delta).rem_euclid(len)) as usize]
            }
            None if delta >= 0 => enabled[0],
            None => *enabled.last().expect("enabled is non-empty"),
        };
        if self.highlighted == Some(next) {
            return false;
        }
        self.highlighted = Some(next);
        true
    }

    pub fn commit_highlighted(&mut self) -> Option<DropdownEvent<Arc<str>>> {
        let index = self.highlighted?;
        self.select_index(index)
    }

    pub fn select_index(&mut self, index: usize) -> Option<DropdownEvent<Arc<str>>> {
        let option = self.options.get(index)?;
        if option.disabled || self.inactive() {
            return None;
        }
        let value = Arc::clone(&option.value);
        match &mut self.selection {
            DropdownSelection::Single(current) => {
                *current = Some(Arc::clone(&value));
                let _ = self.close();
                Some(DropdownEvent::Select(value))
            }
            DropdownSelection::Multiple(values) => {
                if let Some(position) = values.iter().position(|item| item == &value) {
                    values.remove(position);
                } else {
                    values.push(Arc::clone(&value));
                }
                Some(DropdownEvent::Toggle(value))
            }
        }
    }

    fn first_enabled(&self) -> Option<usize> {
        self.options.iter().position(|option| !option.disabled)
    }

    fn option_data(&self) -> Vec<SelectOptionData> {
        self.options
            .iter()
            .map(|option| {
                let chosen = match &self.selection {
                    DropdownSelection::Multiple(values) => {
                        values.iter().any(|value| value == &option.value)
                    }
                    DropdownSelection::Single(value) => value.as_ref() == Some(&option.value),
                };
                SelectOptionData {
                    // Known by its value to assistive technology, which
                    // hears the chosen options as selected.
                    key: Some(crate::menus::menu_item_key(&option.value)),
                    label: Arc::clone(&option.label),
                    content: option.content.clone(),
                    hint: option.hint.clone(),
                    disabled: option.disabled,
                    checked: chosen && matches!(self.selection, DropdownSelection::Multiple(_)),
                    icon: None,
                    image: None,
                    accessible_name: None,
                    mark: match &self.selection {
                        DropdownSelection::Multiple(_) => crate::MenuItemMark::Check(chosen),
                        DropdownSelection::Single(_) => crate::MenuItemMark::Radio(chosen),
                    },
                }
            })
            .collect()
    }

    fn effective_style(&self, recipe: &nana_ui_core::SelectRecipe) -> NodeStyle {
        let mut style = self.style.clone();
        let (_, placeholder) = self.display_label();
        style.foreground = Some(if self.inactive() {
            recipe.disabled_foreground
        } else if placeholder {
            recipe.placeholder
        } else {
            recipe.foreground
        });
        style.background = Some(if self.inactive() {
            recipe.inactive_background
        } else {
            recipe.background
        });
        style.border = Some(if self.invalid {
            recipe.invalid_border
        } else if self.opened {
            recipe.open_border
        } else {
            recipe.border
        });
        style.interaction.hovered.border = Some(if self.invalid {
            recipe.invalid_border
        } else {
            recipe.hover_border
        });
        style.interaction.focused.border = Some(if self.invalid {
            recipe.invalid_border
        } else {
            recipe.focus_border
        });
        style.interaction.focused.background_mix = Some(recipe.focus_background_mix);
        style.interaction.disabled = SemanticPaint {
            foreground: Some(recipe.disabled_foreground),
            background: Some(recipe.disabled_background),
            border: Some(recipe.disabled_border),
            ..SemanticPaint::default()
        };
        let has_explicit_height = style.layout.height.is_some();
        {
            let layout = Arc::make_mut(&mut style.layout);
            if layout.width.is_none() {
                layout.width = Some(nana_ui_core::LengthSpec::Fill);
            }
            // As `Select`: the resting edge is the theme's hairline, an
            // invalid open field the recipe's width.
            let invalid_open = self.invalid && self.opened;
            layout.border_width = Some(if invalid_open {
                recipe.invalid_open_border_width
            } else {
                nana_ui_core::HAIRLINE
            });
            layout.theme.border_width = (!invalid_open).then(|| {
                nana_ui_core::ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into()
            });
        }
        if has_explicit_height {
            style.control_height = None;
        } else if style.control_height.is_none() {
            style.control_height = Some(nana_ui_core::ControlHeight::Exact(self.size));
        }
        if self.bare_trigger {
            style = bare_field_style(style, self.opened, self.invalid, recipe);
        }
        style
    }
}

fn bare_field_style(
    mut style: NodeStyle,
    open: bool,
    invalid: bool,
    recipe: &nana_ui_core::SelectRecipe,
) -> NodeStyle {
    style.background = open.then_some(recipe.bare_open_background);
    style.border = invalid.then_some(recipe.invalid_border);
    style.interaction.hovered.background = Some(recipe.bare_hover_background);
    style.interaction.hovered.border = style.border;
    style.interaction.pressed.background = Some(recipe.bare_pressed_background);
    style.interaction.focused.border = style.border;
    style.interaction.focused.background_mix = None;
    style.interaction.disabled.background = None;
    style.interaction.disabled.border = None;
    if !invalid {
        let layout = Arc::make_mut(&mut style.layout);
        layout.border_width = Some(0.0);
        layout.theme.border_width = None;
    }
    style
}

impl ComponentView for Dropdown {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::DROPDOWN.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::toggle_dropdown),
        activate_at: Some(crate::AppContext::activate_dropdown_at),
        close_options: Some(|context, entity| {
            context.update_component(entity, |dropdown, cx| {
                if let Some(event) = dropdown.close() {
                    cx.emit(event);
                    true
                } else {
                    false
                }
            })
        }),
        capabilities: Some(|caps| {
            caps.add_choice_hook(&DROPDOWN_KEY_HOOKS);
        }),
        a11y: Some(&DROPDOWN_A11Y),
        pointer: Some(&crate::framework::DROPDOWN_MENU_POINTER),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // Selection and options are the application's; the open menu, its
        // keyboard highlight and its scroll belong to the interaction in
        // flight, and survive a refresh that did not touch those props.
        if next.inactive() {
            next.opened = false;
            next.highlighted = None;
            next.menu_scroll = SelectMenuScroll::default();
        } else if self.selection == next.selection && self.options == next.options {
            next.opened = self.opened;
            next.highlighted = self.highlighted;
            next.menu_scroll = self.menu_scroll;
        }
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "dropdown".into(),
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
        let visual = SelectVisual {
            label: Arc::clone(&label),
            hint: None,
            image: None,
            placeholder,
            size: self.size,
            opened: self.opened && !self.inactive(),
            invalid: self.invalid,
            loading: self.loading,
            options: self.option_data().into(),
            highlighted: self.highlighted,
            menu_scroll: self.menu_scroll,
            menu_room: crate::select::menu_room(self.opened && !self.inactive(), id, world),
            checkable: matches!(self.selection, DropdownSelection::Multiple(_)),
            fit_options: self.fit_options,
            overlay_mount: self.overlay_mount,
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
                label: Some(self.accessible_name.clone().unwrap_or(label)),
                description: self.accessible_description.clone(),
                value: match &self.selection {
                    DropdownSelection::Single(value) => value.clone(),
                    DropdownSelection::Multiple(values) => values
                        .first()
                        .cloned()
                        .filter(|_| !values.is_empty())
                        .map(|_| Arc::from(multiple_label(values, &self.options))),
                },
                disabled: self.inactive(),
                busy: self.loading,
                invalid: self.invalid,
                selected: Some(self.opened && !self.inactive()),
                ..AccessibilityState::default()
            },
        );
    }
}

pub(crate) fn activate_dropdown_at(
    dropdown: &mut Dropdown,
    menu: Option<&crate::SelectMenuGeometry>,
    field: crate::LayoutBox,
    x: f32,
    y: f32,
) -> Option<DropdownEvent<Arc<str>>> {
    if dropdown.opened {
        if let Some(menu) = menu
            && let Some(index) = select_option_at(menu, x, y)
        {
            return dropdown.select_index(index);
        }
        if field.contains(x, y) {
            return dropdown.toggle_open();
        }
        return dropdown.close();
    }
    if field.contains(x, y) {
        dropdown.toggle_open()
    } else {
        None
    }
}

fn multiple_label(values: &[Arc<str>], options: &[DropdownOption]) -> String {
    let labels = values
        .iter()
        .filter_map(|value| {
            options
                .iter()
                .find(|option| &option.value == value)
                .map(|option| option.label.as_ref())
        })
        .collect::<Vec<_>>();
    match labels.as_slice() {
        [] => String::new(),
        [first] => (*first).to_owned(),
        [first, second] => format!("{first}, {second}"),
        [first, second, rest @ ..] => format!("{first}, {second} +{}", rest.len()),
    }
}

static DROPDOWN_A11Y: crate::framework::A11yBehavior = crate::framework::A11yBehavior {
    activate_select_option: Some(AppContext::activate_select_option),
    set_expanded: Some(|cx, id, expand| cx.set_dropdown_opened(Entity::from_stable_id(id), expand)),
    ..crate::framework::A11yBehavior::EMPTY
};

/// The router reaches this list's keyboard only once one exists.
static DROPDOWN_KEY_HOOKS: crate::framework::ChoiceKeyHooks = crate::framework::ChoiceKeyHooks {
    adjust: crate::AppContext::adjust_focused_dropdown,
    commit: crate::AppContext::commit_focused_dropdown,
    commit_on_space: true,
};

#[cfg(test)]
mod tests {
    #[test]
    fn refreshing_props_keeps_an_open_menu_and_its_highlight() {
        let options = [DropdownOption::new("a", "A"), DropdownOption::new("b", "B")];
        let mut dropdown = Dropdown::single(Some("a"))
            .options(options.clone())
            .opened(true);
        dropdown.highlighted = Some(1);

        // The shape an application refresh takes: rebuild from state.
        crate::ComponentView::reconcile(
            &mut dropdown,
            Dropdown::single(Some("a"))
                .options(options.clone())
                .invalid(true),
        );
        assert!(
            dropdown.opened,
            "an unrelated prop change keeps the menu open"
        );
        assert_eq!(dropdown.highlighted, Some(1));

        // A real selection change does replace the interaction.
        crate::ComponentView::reconcile(
            &mut dropdown,
            Dropdown::single(Some("b")).options(options),
        );
        assert!(!dropdown.opened);
        assert_eq!(dropdown.highlighted, None);
    }

    use super::*;
    use crate::DocumentId;
    use crate::framework::AppContext;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn sample() -> Dropdown {
        Dropdown::multiple(["0", "100"])
            .placeholder("强度")
            .options([
                DropdownOption::new("0", "关闭"),
                DropdownOption::new("50", "平衡").disabled(true),
                DropdownOption::new("100", "最大").hint("峰值"),
            ])
    }

    #[test]
    fn bare_trigger_drops_the_resting_field_chrome_but_keeps_feedback() {
        let field = Dropdown::single(Some("a"))
            .options([DropdownOption::new("a", "A")])
            .bare_trigger(true);
        let recipe = &nana_ui_core::SelectRecipe::DEFAULT;
        let style = field.effective_style(recipe);
        assert_eq!(style.background, None);
        assert_eq!(style.border, None);
        assert_eq!(style.layout.border_width, Some(0.0));
        assert_eq!(
            style.interaction.hovered.background,
            Some(nana_ui_core::SemanticColorRole::Hover)
        );
        let open = field.clone().opened(true).effective_style(recipe);
        assert_eq!(
            open.background,
            Some(nana_ui_core::SemanticColorRole::Hover)
        );
        let invalid = field.invalid(true).effective_style(recipe);
        assert_eq!(
            invalid.border,
            Some(nana_ui_core::SemanticColorRole::Danger)
        );
        assert_ne!(invalid.layout.border_width, Some(0.0));
    }

    #[test]
    fn multiple_dropdown_keeps_disabled_options_and_summarizes_labels() {
        let mut context = AppContext::new();
        let dropdown = context.create_component(document(), sample()).unwrap();
        let id = dropdown.stable_id();
        assert_eq!(context.world().text(id), Some("关闭, 最大"));
        let Some(SelectVisual { options, .. }) =
            context.world().widget_visual_as::<SelectVisual>(id)
        else {
            panic!("dropdown visual");
        };
        assert_eq!(options.len(), 3);
        assert!(options[1].disabled);
        assert!(options[0].checked);
        assert!(!options[1].checked);
        assert!(options[2].checked);
        assert_eq!(options[2].hint.as_deref(), Some("峰值"));
    }

    #[test]
    fn dropdown_projects_overlay_css_size_into_world_style() {
        let mut dropdown = sample();
        Arc::make_mut(&mut dropdown.style.layout).overlay_css_size_overrides(
            &nana_ui_core::LayoutStyle {
                height: Some(nana_ui_core::LengthSpec::Px(48.0)),
                width: Some(nana_ui_core::LengthSpec::Px(120.0)),
                ..nana_ui_core::LayoutStyle::default()
            },
        );
        let mut context = AppContext::new();
        let dropdown = context.create_component(document(), dropdown).unwrap();
        let layout = context
            .world()
            .node_style(dropdown.stable_id())
            .unwrap()
            .layout
            .as_ref();
        assert_eq!(layout.height, Some(nana_ui_core::LengthSpec::Px(48.0)));
        assert_eq!(layout.width, Some(nana_ui_core::LengthSpec::Px(120.0)));
        assert_ne!(
            layout.height,
            Some(nana_ui_core::LengthSpec::Px(
                nana_ui_core::ControlSize::Medium.height_in(nana_ui_core::UI_METRICS)
            ))
        );
    }

    #[test]
    fn toggle_does_not_close_a_multiple_menu_and_skips_disabled() {
        let mut dropdown = sample().opened(true);
        assert!(dropdown.opened);
        assert!(dropdown.select_index(1).is_none());
        let event = dropdown.select_index(0).expect("toggle 关闭");
        assert_eq!(event, DropdownEvent::Toggle(Arc::from("0")));
        assert!(dropdown.opened);
        match &dropdown.selection {
            DropdownSelection::Multiple(values) => {
                assert_eq!(values.as_slice(), [Arc::<str>::from("100")]);
            }
            DropdownSelection::Single(_) => panic!("multiple"),
        }
    }

    #[test]
    fn single_dropdown_selects_and_closes() {
        let mut dropdown = Dropdown::single(None::<&str>)
            .options([
                DropdownOption::new("code", "Code"),
                DropdownOption::new("preview", "Preview"),
            ])
            .opened(true);
        let event = dropdown.select_index(1).expect("select");
        assert_eq!(event, DropdownEvent::Select(Arc::from("preview")));
        assert!(!dropdown.opened);
    }

    #[test]
    fn fit_options_propagates_to_select_visual() {
        let mut context = AppContext::new();
        let dropdown = context
            .create_component(
                document(),
                Dropdown::single(Some("a"))
                    .options([DropdownOption::new("a", "A long option label")])
                    .fit_options(true),
            )
            .unwrap();
        let visual = context
            .world()
            .widget_visual_as::<crate::SelectVisual>(dropdown.stable_id())
            .expect("select visual");
        assert!(visual.fit_options);
    }
}
