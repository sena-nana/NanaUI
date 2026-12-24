//! Searchable single-value field. Query uses committed TextInput state.

use std::sync::Arc;

use nana_ui_core::{ControlSize, Icon, SemanticColorRole};

use crate::query::query_matches;
use crate::select::{field_style_for_size, menu_option_label, select_option_at};
use crate::view_components::project_common;
use crate::{
    AccessibilityRole, AccessibilityState, AppContext, ComponentView, Entity, InteractionState,
    ListboxState, MutationQueue, NodeKind, NodeStyle, SelectOptionData, SelectVisual, StableNodeId,
    TextContent, TextInputState, UiWorld,
};

#[derive(Debug, Clone, PartialEq)]
pub struct SearchDropdownOption {
    pub value: Arc<str>,
    pub label: Arc<str>,
    pub content: Option<Arc<crate::InlineContent>>,
    pub hint: Option<Arc<str>>,
    /// Draw the hint as a tag. See [`Self::hint_fill`](fn@Self::hint_fill).
    pub hint_fill: Option<SemanticColorRole>,
    pub icon: Option<Icon>,
    pub disabled: bool,
    pub keywords: Option<Arc<str>>,
    /// Choosing it leaves the menu open and the value as it was: a row that
    /// changes what the list shows, such as a level to step into.
    pub keep_open: bool,
}

impl SearchDropdownOption {
    pub fn new(value: impl Into<Arc<str>>, label: impl Into<Arc<str>>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            content: None,
            hint: None,
            hint_fill: None,
            icon: None,
            disabled: false,
            keywords: None,
            keep_open: false,
        }
    }

    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = hint.into();
        self.hint = (!hint.is_empty()).then_some(hint);
        self
    }

    /// Draw the hint as a tag: a pill of `role` behind it, at the row's end.
    pub fn hint_fill(mut self, role: SemanticColorRole) -> Self {
        self.hint_fill = Some(role);
        self
    }

    /// Leave the menu open when this row is chosen; see
    /// [`Self::keep_open`](field@Self::keep_open).
    pub fn keep_open(mut self, keep_open: bool) -> Self {
        self.keep_open = keep_open;
        self
    }

    /// Leading icon displayed beside this option in the menu.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// Disables selection and keyboard navigation onto this option while keeping
    /// it visible in the dropdown list.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// Extra searchable text matched alongside `label`, `value`, and `hint`.
    pub fn keywords(mut self, keywords: impl Into<Arc<str>>) -> Self {
        let kw = keywords.into();
        self.keywords = (!kw.is_empty()).then_some(kw);
        self
    }

    /// Fill-colour spans over the label; see [`crate::SelectOptionData::content`].
    pub fn content(mut self, content: impl Into<crate::InlineContent>) -> Self {
        (self.label, self.content) = crate::select::option_content(content.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SearchDropdownEvent {
    Search(String),
    Select(Arc<str>),
    Opened,
    Closed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SearchDropdown {
    pub value: Option<Arc<str>>,
    pub options: Vec<SearchDropdownOption>,
    pub placeholder: Option<Arc<str>>,
    pub size: ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub invalid: bool,
    /// Whether the menu is open, where its highlight is and how it is
    /// scrolled. See [`ListboxState`].
    pub menu: ListboxState,
    pub state: TextInputState,
    /// Visual mounting scope for the open dropdown menu (defaults to
    /// [`nana_ui_core::OverlayMount::NearestModal`]). The field itself
    /// remains inside its ancestor chain.
    pub overlay_mount: nana_ui_core::OverlayMount,
    /// Minimum number of options before search filtering / editable query mode
    /// activates (defaults to `0`, meaning search is always enabled).
    pub min_search_items: usize,
    /// Optional custom trigger node rendered inside the dropdown trigger in
    /// place of the default label/arrow chrome.
    pub trigger_content: Option<StableNodeId>,
    /// Whether the open menu is as wide as its widest row. See
    /// [`Self::fit_options`].
    pub fit_options: bool,
    pub style: NodeStyle,
}

impl SearchDropdown {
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
            placeholder: None,
            size: ControlSize::Medium,
            disabled: false,
            loading: false,
            invalid: false,
            menu: ListboxState::default(),
            state: TextInputState::new(""),
            overlay_mount: nana_ui_core::OverlayMount::NearestModal,
            min_search_items: 0,
            trigger_content: None,
            fit_options: false,
            style: field_style_for_size(ControlSize::Medium),
        }
    }

    pub fn options(mut self, options: impl IntoIterator<Item = SearchDropdownOption>) -> Self {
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

    /// Set where the open dropdown menu mounts visually in the scene tree
    /// (defaults to [`nana_ui_core::OverlayMount::NearestModal`]).
    /// Make the open menu as wide as its widest row when the field is
    /// narrower, as [`crate::Dropdown::fit_options`] does. A dropdown with
    /// its own trigger content keeps the trigger sized by that content.
    pub fn fit_options(mut self, fit: bool) -> Self {
        self.fit_options = fit;
        self
    }

    pub fn overlay_mount(mut self, mount: nana_ui_core::OverlayMount) -> Self {
        self.overlay_mount = mount;
        self
    }

    /// Sets the minimum number of options required before search filtering
    /// activates. When `options.len() < min_search_items`, the dropdown acts as
    /// a standard non-editable selector showing all options.
    pub fn min_search_items(mut self, min_items: usize) -> Self {
        self.min_search_items = min_items;
        self
    }

    /// Uses `content` as a custom trigger view inside the dropdown trigger
    /// instead of drawing the default label/arrow chrome.
    pub fn trigger_content(mut self, content: StableNodeId) -> Self {
        self.trigger_content = Some(content);
        self
    }

    /// Whether search filtering is currently enabled for this option count.
    pub fn search_enabled(&self) -> bool {
        self.options.len() >= self.min_search_items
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
        let highlighted = self.first_visible();
        self.menu.set_opened(opened, || highlighted);
        self
    }

    pub fn query(mut self, query: impl Into<String>) -> Self {
        let query = query.into();
        self.state = TextInputState::new(query);
        self
    }

    /// The current search text, owned by the retained text input state.
    pub fn query_text(&self) -> &str {
        self.state.value.as_str()
    }

    pub fn inactive(&self) -> bool {
        self.disabled || self.loading
    }

    pub fn visible_indices(&self) -> Vec<usize> {
        let query = if self.search_enabled() {
            self.query_text()
        } else {
            ""
        };
        self.options
            .iter()
            .enumerate()
            .filter(|(_, option)| option_matches(option, query))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn display_label(&self) -> (Arc<str>, bool) {
        if self.menu.opened
            && !self.inactive()
            && self.search_enabled()
            && self.trigger_content.is_none()
        {
            if self.query_text().is_empty() {
                return (
                    self.placeholder.clone().unwrap_or_else(|| Arc::from("")),
                    true,
                );
            }
            return (Arc::from(self.query_text()), false);
        }
        if let Some(value) = &self.value
            && let Some(option) = self.options.iter().find(|option| &option.value == value)
        {
            return (
                menu_option_label(&SelectOptionData {
                    key: None,
                    label: Arc::clone(&option.label),
                    content: option.content.clone(),
                    hint: option.hint.clone(),
                    hint_fill: None,
                    disabled: false,
                    checked: false,
                    icon: None,
                    image: None,
                    accessible_name: None,
                    mark: crate::MenuItemMark::Command,
                }),
                false,
            );
        }
        (
            self.placeholder.clone().unwrap_or_else(|| Arc::from("")),
            true,
        )
    }

    pub fn toggle_open(&mut self) -> Option<SearchDropdownEvent> {
        if self.inactive() {
            return None;
        }
        let highlighted = self.first_visible();
        self.menu.set_opened(!self.menu.opened, || highlighted);
        Some(if self.menu.opened {
            SearchDropdownEvent::Opened
        } else {
            SearchDropdownEvent::Closed
        })
    }

    pub fn close(&mut self) -> Option<SearchDropdownEvent> {
        self.menu.close().then_some(SearchDropdownEvent::Closed)
    }

    pub fn set_query(&mut self, query: impl Into<String>) -> SearchDropdownEvent {
        let query = query.into();
        self.state.replace_value(query.clone());
        self.highlight_first_match();
        SearchDropdownEvent::Search(query)
    }

    /// A new query lists other rows: highlight the first and show it.
    fn highlight_first_match(&mut self) {
        self.menu.highlighted = self.first_visible();
        self.menu.scroll.offset = None;
    }

    pub fn highlight_delta(&mut self, delta: i32) -> bool {
        if self.inactive() {
            return false;
        }
        let (options, query) = (
            &self.options,
            if self.search_enabled() {
                self.state.value.as_str()
            } else {
                ""
            },
        );
        self.menu.step(options.len(), delta, |index| {
            !options[index].disabled && option_matches(&options[index], query)
        })
    }

    pub fn commit_highlighted(&mut self) -> Option<SearchDropdownEvent> {
        let index = self.menu.highlighted?;
        self.select_index(index)
    }

    pub fn replace_selection(&mut self, text: &str) -> bool {
        if !self.state.replace_selection(text) {
            return false;
        }
        self.highlight_first_match();
        true
    }

    /// Delete IME surrounding text; `composing` keeps the selection a preedit
    /// stands in for (see [`crate::TextInputState::delete_ime_surrounding`]).
    pub fn delete_surrounding(
        &mut self,
        before_bytes: usize,
        after_bytes: usize,
        composing: bool,
    ) -> bool {
        if !self
            .state
            .delete_ime_surrounding(before_bytes, after_bytes, composing)
        {
            return false;
        }
        self.highlight_first_match();
        true
    }

    pub fn select_index(&mut self, index: usize) -> Option<SearchDropdownEvent> {
        let option = self.options.get(index)?;
        let query = if self.search_enabled() {
            self.query_text()
        } else {
            ""
        };
        if self.inactive() || option.disabled || !option_matches(option, query) {
            return None;
        }
        let value = Arc::clone(&option.value);
        if option.keep_open {
            // The rows about to show are others: nothing in them is
            // highlighted or scrolled to yet.
            self.menu.highlighted = None;
            self.menu.scroll.offset = None;
            return Some(SearchDropdownEvent::Select(value));
        }
        self.value = Some(Arc::clone(&value));
        let _ = self.close();
        Some(SearchDropdownEvent::Select(value))
    }

    fn first_visible(&self) -> Option<usize> {
        let query = if self.search_enabled() {
            self.query_text()
        } else {
            ""
        };
        self.visible_indices().into_iter().find(|&index| {
            !self.options[index].disabled && option_matches(&self.options[index], query)
        })
    }

    fn option_data(&self) -> Vec<SelectOptionData> {
        let visible = self.visible_indices();
        visible
            .into_iter()
            .map(|index| {
                let option = &self.options[index];
                SelectOptionData {
                    // Known by its value, so an option keeps its
                    // accessibility node while the query filters the rest.
                    key: Some(crate::menus::menu_item_key(&option.value)),
                    label: Arc::clone(&option.label),
                    content: option.content.clone(),
                    hint: option.hint.clone(),
                    hint_fill: option.hint_fill,
                    disabled: option.disabled,
                    checked: false,
                    icon: option.icon,
                    image: None,
                    accessible_name: None,
                    // A row that keeps the menu open picks nothing.
                    mark: if option.keep_open {
                        crate::MenuItemMark::Command
                    } else {
                        crate::MenuItemMark::Radio(self.value.as_ref() == Some(&option.value))
                    },
                }
            })
            .collect()
    }

    /// The highlighted option's row in the open menu, which lists only the
    /// options the query matches.
    pub(crate) fn highlighted_visible(&self) -> Option<usize> {
        let highlighted = self.menu.highlighted?;
        self.visible_indices()
            .into_iter()
            .position(|index| index == highlighted)
    }
}

impl ComponentView for SearchDropdown {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::SEARCH_DROPDOWN.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::toggle_search_dropdown),
        activate_at: Some(crate::AppContext::activate_search_dropdown_at),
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
            caps.add_choice_hook(&SEARCH_DROPDOWN_KEY_HOOKS);
        }),
        editable: Some(&crate::framework::Editable::<Self>::HOOKS),
        pointer: Some(&crate::framework::SEARCH_DROPDOWN_MENU_POINTER),
        a11y: Some(&SEARCH_DROPDOWN_A11Y),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn reconcile(&mut self, mut next: Self) {
        // The filter field's text state is the user's typing, not application
        // props: a refresh must not reset the caret mid-query.
        if next.inactive() {
            next.menu.close();
        } else if self.value == next.value && self.options == next.options {
            next.menu.carry(&self.menu);
            next.state = self.state.clone();
        }
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "search-dropdown".into(),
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
            // The field shows what it searches, label and hint as one line.
            label: Arc::clone(&label),
            hint: None,
            image: None,
            placeholder,
            size: self.size,
            opened: self.menu.opened && !self.inactive(),
            invalid: self.invalid,
            loading: self.loading,
            options: self.option_data().into(),
            highlighted: self.highlighted_visible(),
            menu_scroll: self.menu.scroll,
            menu_room: crate::select::menu_room(self.menu.opened && !self.inactive(), id, world),
            checkable: false,
            fit_options: self.fit_options,
            overlay_mount: self.overlay_mount,
            trigger_content: self.trigger_content,
            bare: false,
        };
        if world.widget_visual_as::<SelectVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        // While open the query input owns the node text; `SetTextInput`
        // rewrites it either way, so the label goes in after the input is gone.
        let editing_query = self.menu.opened
            && !self.inactive()
            && self.search_enabled()
            && self.trigger_content.is_none();
        if editing_query {
            if world
                .text_input(id)
                .is_none_or(|current| current != self.state)
            {
                mutations.set_text_input(id, Some(self.state.clone()));
            }
        } else {
            let had_input = world.text_input(id).is_some();
            if had_input {
                mutations.set_text_input(id, None);
            }
            if self.trigger_content.is_none()
                && (had_input || world.text(id) != Some(label.as_ref()))
            {
                mutations.set_text(
                    id,
                    TextContent {
                        value: label.to_string().into(),
                    },
                );
            }
        }
        let recipe = world.node_theme(id).recipes().select();
        let mut style = self.style.clone();
        style.set_foreground(Some(if self.inactive() {
            recipe.field.disabled_foreground
        } else if placeholder {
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
            recipe.field.focus_border,
        );
        project_common(
            id,
            world,
            mutations,
            &style,
            InteractionState {
                pointer_events: !self.inactive(),
                focusable: !self.inactive(),
            },
            AccessibilityState {
                role: AccessibilityRole::ComboBox,
                label: Some(label),
                value: self.value.clone(),
                disabled: self.inactive(),
                busy: self.loading,
                invalid: self.invalid,
                editable: editing_query,
                selected: Some(self.menu.opened && !self.inactive()),
                ..AccessibilityState::default()
            },
        );
    }
}

pub(crate) fn activate_search_dropdown_at(
    dropdown: &mut SearchDropdown,
    menu: Option<&crate::SelectMenuGeometry>,
    field: crate::LayoutBox,
    x: f32,
    y: f32,
) -> Option<SearchDropdownEvent> {
    if dropdown.menu.opened {
        if let Some(menu) = menu
            && let Some(visible) = select_option_at(menu, x, y)
        {
            let index = dropdown.visible_indices().get(visible).copied()?;
            return dropdown.select_index(index);
        }
        if field.contains(x, y) {
            return None;
        }
        return dropdown.close();
    }
    if field.contains(x, y) {
        dropdown.toggle_open()
    } else {
        None
    }
}

fn option_matches(option: &SearchDropdownOption, query: &str) -> bool {
    query_matches(&option.label, query)
        || query_matches(&option.value, query)
        || option
            .hint
            .as_ref()
            .is_some_and(|hint| query_matches(hint, query))
        || option
            .keywords
            .as_ref()
            .is_some_and(|kw| query_matches(kw, query))
}

static SEARCH_DROPDOWN_A11Y: crate::framework::A11yBehavior = crate::framework::A11yBehavior {
    activate_select_option: Some(AppContext::activate_select_option),
    set_expanded: Some(|cx, id, expand| {
        cx.set_search_dropdown_opened(Entity::from_stable_id(id), expand)
    }),
    ..crate::framework::A11yBehavior::EMPTY
};

/// The router reaches this list's keyboard only once one exists.
static SEARCH_DROPDOWN_KEY_HOOKS: crate::framework::ChoiceKeyHooks =
    crate::framework::ChoiceKeyHooks {
        adjust: crate::AppContext::adjust_focused_search_dropdown,
        commit: crate::AppContext::commit_focused_search_dropdown,
        commit_on_space: false,
    };

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DocumentId;
    use crate::framework::AppContext;

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn sample() -> SearchDropdown {
        SearchDropdown::new(None::<&str>)
            .placeholder("搜索选项")
            .options([
                SearchDropdownOption::new("1", "第一个选项").hint("Alpha"),
                SearchDropdownOption::new("2", "第二个选项").hint("Beta"),
                SearchDropdownOption::new("3", "第三个选项").hint("Gamma"),
            ])
    }

    #[test]
    fn query_filters_label_and_hint() {
        let mut dropdown = sample().opened(true);
        dropdown.set_query("beta");
        assert_eq!(dropdown.visible_indices(), vec![1]);
        let event = dropdown.select_index(1).expect("select");
        assert_eq!(event, SearchDropdownEvent::Select(Arc::from("2")));
        assert!(!dropdown.menu.opened);
        assert_eq!(dropdown.value.as_deref(), Some("2"));
    }

    #[test]
    fn a_keep_open_option_reports_without_choosing_or_closing() {
        let mut dropdown = SearchDropdown::new(Some("1"))
            .options([
                SearchDropdownOption::new("1", "First"),
                SearchDropdownOption::new("more", "More").keep_open(true),
            ])
            .opened(true);
        let event = dropdown.select_index(1).expect("reported");
        assert_eq!(event, SearchDropdownEvent::Select(Arc::from("more")));
        assert!(dropdown.menu.opened);
        assert_eq!(dropdown.value.as_deref(), Some("1"));
        assert_eq!(dropdown.menu.highlighted, None);
    }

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

    #[test]
    fn a_fitted_menu_is_wider_than_a_narrow_trigger_of_its_own() {
        let mut context = AppContext::new();
        let trigger = context
            .create_component(document(), crate::Text::new("Go"))
            .unwrap()
            .stable_id();
        let narrow = |fit: bool| {
            let mut dropdown = SearchDropdown::new(Some("go"))
                .options([
                    SearchDropdownOption::new("go", "Go"),
                    SearchDropdownOption::new("cam", "A rather long camera name"),
                ])
                .fit_options(fit)
                .opened(true);
            dropdown.trigger_content = Some(trigger);
            dropdown.style.layout = std::sync::Arc::new(nana_ui_core::LayoutStyle {
                width: Some(nana_ui_core::LengthSpec::Px(60.0)),
                ..Default::default()
            });
            dropdown
        };
        let dropdown = context.create_component(document(), narrow(false)).unwrap();
        let id = dropdown.stable_id();
        let mut shaper = crate::MeasureTextShaper;
        frame(&mut context, &mut shaper);
        let menu = |context: &AppContext| {
            context
                .world()
                .select_geometry(id)
                .and_then(|geometry| geometry.menu)
                .expect("open menu")
        };
        let field = context.world().component_layout_box(id).unwrap();
        let held = menu(&context).surface.width;
        context
            .update_component(dropdown, |current, _| current.fit_options = true)
            .unwrap();
        frame(&mut context, &mut shaper);
        let fitted = menu(&context).surface.width;
        assert!(fitted > held, "{held} -> {fitted}");
        assert_eq!(context.world().component_layout_box(id).unwrap(), field);
    }

    #[test]
    fn opened_field_projects_the_query() {
        let mut context = AppContext::new();
        let dropdown = context
            .create_component(document(), sample().query("Be").opened(true))
            .unwrap();
        let id = dropdown.stable_id();
        assert_eq!(context.world().text(id), Some("Be"));
        assert!(context.world().text_input(id).is_some());
        let Some(SelectVisual {
            opened: true,
            options,
            ..
        }) = context.world().widget_visual_as::<SelectVisual>(id)
        else {
            panic!("search visual");
        };
        assert_eq!(options.len(), 1);
        assert_eq!(options[0].hint.as_deref(), Some("Beta"));
    }

    #[test]
    fn opened_search_commits_ime_into_the_query() {
        let mut context = AppContext::new();
        let dropdown = context
            .create_component(document(), sample().opened(true))
            .unwrap();
        context
            .focus_node(document(), dropdown.stable_id())
            .unwrap();
        assert!(context.commit_ime(document(), "Beta").unwrap());
        context
            .read(dropdown, |dropdown| {
                assert_eq!(dropdown.query_text(), "Beta");
                assert_eq!(dropdown.visible_indices(), vec![1]);
            })
            .unwrap();
    }

    #[test]
    fn text_input_state_is_the_query_authority() {
        let mut dropdown = sample().query("alpha");
        dropdown.state.replace_value("beta");

        assert_eq!(dropdown.query_text(), "beta");
        assert_eq!(dropdown.visible_indices(), vec![1]);
    }

    #[test]
    fn search_dropdown_supports_icon_disabled_keywords_and_min_search_items() {
        let mut dropdown = SearchDropdown::new(None::<&str>)
            .min_search_items(4)
            .options([
                SearchDropdownOption::new("cam", "Camera")
                    .icon(crate::Icons::Search)
                    .keywords("webcam capture"),
                SearchDropdownOption::new("locked", "Locked").disabled(true),
            ]);
        // Only 2 options (< min_search_items 4): search is disabled, all rows stay visible.
        assert!(!dropdown.search_enabled());
        dropdown.set_query("webcam");
        assert_eq!(dropdown.visible_indices(), vec![0, 1]);
        // Disabled option cannot be selected.
        assert_eq!(dropdown.select_index(1), None);

        // Lower threshold -> keyword match filters down to `cam` and carries its icon.
        dropdown = dropdown.min_search_items(1);
        assert!(dropdown.search_enabled());
        assert_eq!(dropdown.visible_indices(), vec![0]);
        let data = dropdown.option_data();
        assert_eq!(data[0].icon, Some(crate::Icons::Search));
    }
}
