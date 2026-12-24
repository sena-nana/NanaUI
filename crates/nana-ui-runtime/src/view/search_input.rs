//! Lightweight search input composite ([`SearchInput`]): leading search
//! icon, text input, conditional clear button, and Escape-to-clear/blur.

use std::borrow::Cow;
use std::sync::{Arc, Mutex};

use crate::Icons;
use nana_ui_core::{
    AlignSpec, ControlHeight, ControlSize, LengthSpec, RadiusTier, SemanticColorRole, SpacingStep,
    TypeRole,
};

use super::controls::icon_button;
use super::node::{IntoView, NodeRef, ViewBuilder, node_ref, widget};
use super::prop::{IntoProp, PropSource};
use super::reactive::{Signal, on_mount, signal};
use super::structural::when;
use crate::{
    Entity, FocusWithinChanged, IconGlyph, NodeStyle, PointerHoverChanged, SemanticPaint, Stack,
    TextChanged, TextInput, TextSubmitted,
};

/// Declarative search field with leading search glyph, conditional clear
/// action, and Escape-to-clear-then-blur keyboard behavior.
///
/// The shell around the glyph, the field and the clear button draws the
/// surface, the corners and the one border; the field inside it has no
/// chrome of its own. [`Self::radius`] and [`Self::shell_style`] restyle
/// the shell.
pub struct SearchInput {
    query: Signal<String>,
    placeholder: PropSource<Arc<str>>,
    accessible_name: PropSource<Arc<str>>,
    clear_label: PropSource<Arc<str>>,
    disabled: PropSource<bool>,
    size: ControlSize,
    radius: RadiusTier,
    icon_size: Option<f32>,
    shell_style: Option<Box<dyn FnOnce(&mut NodeStyle) + 'static>>,
    input_key: Option<Cow<'static, str>>,
    clear_key: Option<Cow<'static, str>>,
    input_ref: Option<NodeRef>,
    on_change: Option<Arc<Mutex<Box<dyn FnMut(String) + Send + 'static>>>>,
    on_submit: Option<Arc<Mutex<Box<dyn FnMut(String) + Send + 'static>>>>,
}

/// Create a [`SearchInput`] bound to `query`.
pub fn search_input(query: Signal<String>) -> SearchInput {
    SearchInput {
        query,
        placeholder: PropSource::Const(Arc::from("")),
        accessible_name: PropSource::Const(Arc::from("Search")),
        clear_label: PropSource::Const(Arc::from("Clear")),
        disabled: PropSource::Const(false),
        size: ControlSize::Small,
        radius: RadiusTier::Sm,
        icon_size: None,
        shell_style: None,
        input_key: None,
        clear_key: None,
        input_ref: None,
        on_change: None,
        on_submit: None,
    }
}

impl SearchInput {
    pub fn placeholder(mut self, placeholder: impl IntoProp<Arc<str>>) -> Self {
        self.placeholder = placeholder.into_source();
        self
    }

    pub fn accessible_name(mut self, label: impl IntoProp<Arc<str>>) -> Self {
        self.accessible_name = label.into_source();
        self
    }

    pub fn clear_label(mut self, label: impl IntoProp<Arc<str>>) -> Self {
        self.clear_label = label.into_source();
        self
    }

    pub fn disabled(mut self, disabled: impl IntoProp<bool>) -> Self {
        self.disabled = disabled.into_source();
        self
    }

    pub fn size(mut self, size: ControlSize) -> Self {
        self.size = size;
        self
    }

    /// Corner radius tier of the shell, over the small one it has by
    /// default: `RadiusTier::Full` makes the field a capsule.
    pub fn radius(mut self, radius: RadiusTier) -> Self {
        self.radius = radius;
        self
    }

    /// Size of the leading search glyph in logical px, over the one it
    /// takes from the `Meta` type role by default, to match the glyphs of
    /// the controls beside it.
    pub fn icon_size(mut self, size: f32) -> Self {
        self.icon_size = Some(size);
        self
    }

    /// Edit the shell's style once its defaults are set (the `Subtle`
    /// surface, a hairline border, the radius and padding): another
    /// surface, border width or padding. The border role it leaves is the
    /// resting one; the shell still follows the theme's `InputRecipe` under
    /// the pointer (`hover_border`) and while focused (`focus_border` and
    /// `focus_background_mix`).
    pub fn shell_style(mut self, style: impl FnOnce(&mut NodeStyle) + 'static) -> Self {
        self.shell_style = Some(Box::new(style));
        self
    }

    /// Name the inner [`TextInput`] among the shell's children, as
    /// [`El::key`](super::El::key) does: the last segment of its assembly
    /// path. To name the shell, wrap the search input in
    /// [`keyed`](super::keyed).
    pub fn input_key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.input_key = Some(key.into());
        self
    }

    /// Name the clear button among the shell's children; see
    /// [`Self::input_key`].
    pub fn clear_key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.clear_key = Some(key.into());
        self
    }

    /// Bind a [`NodeRef`] to the inner [`TextInput`].
    pub fn node_ref(mut self, node_ref: NodeRef) -> Self {
        self.input_ref = Some(node_ref);
        self
    }

    pub fn on_change(mut self, handler: impl FnMut(String) + Send + 'static) -> Self {
        self.on_change = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }

    pub fn on_submit(mut self, handler: impl FnMut(String) + Send + 'static) -> Self {
        self.on_submit = Some(Arc::new(Mutex::new(Box::new(handler))));
        self
    }
}

impl IntoView for SearchInput {
    fn build(self, vb: &mut ViewBuilder<'_, '_, '_>) {
        let query = self.query;
        let placeholder = self.placeholder;
        let accessible_name = self.accessible_name;
        let clear_label = Arc::new(Mutex::new(self.clear_label));
        let disabled = Arc::new(Mutex::new(self.disabled));
        let size = self.size;
        let radius = self.radius;
        let icon_size = self.icon_size;
        let shell_style = self.shell_style;
        let input_key = self.input_key;
        let clear_key = self.clear_key;
        let input_ref = self.input_ref.unwrap_or_else(node_ref);
        let on_change = self.on_change;
        let on_submit = self.on_submit;

        let clear_on_esc = on_change.clone();
        on_mount(move |cx| {
            let Some(id) = input_ref.get_untracked() else {
                return;
            };
            let entity = Entity::<TextInput>::from_stable_id(id);
            let _ = cx.on_key(entity, move |key| {
                if key.state == nana_ui_input::KeyState::Pressed
                    && key.logical.0.as_ref() == "Escape"
                {
                    if !query.get_untracked().is_empty() {
                        query.set(String::new());
                        if let Some(cb) = &clear_on_esc
                            && let Ok(mut f) = cb.lock()
                        {
                            f(String::new());
                        }
                        return true;
                    }
                    return false;
                }
                false
            });
        });

        let change_cb = on_change.clone();
        let clear_cb = on_change.clone();

        let mut leading_icon = IconGlyph::new(Icons::Search)
            .size_role(TypeRole::Meta)
            .role(SemanticColorRole::Muted)
            .decorative();
        if let Some(size) = icon_size {
            leading_icon = leading_icon.size(size);
        }
        Arc::make_mut(&mut leading_icon.style.layout).flex_shrink = Some(f32::default());
        let leading = widget(leading_icon);

        let disabled_field = Arc::clone(&disabled);
        let disabled_outer = Arc::clone(&disabled);
        let focus_within = signal(false);
        let hovered = signal(false);
        let theme = crate::view::theme_signal();

        let mut input_component = TextInput::new(query.get_untracked()).size(size);
        // Strip the inner TextInput chrome so only the outer Stack paints
        // the surface, corners, resting/hover border, and focus ring.
        input_component.style.set_background(None);
        input_component.style.set_border(None);
        input_component.style.clear_corners();
        input_component.style.set_control_height(None);
        input_component.style.set_control_padding_x(None);
        input_component.style.interaction = crate::InteractionStyle {
            disabled: SemanticPaint {
                foreground: Some(SemanticColorRole::Faint),
                ..SemanticPaint::default()
            },
            ..crate::InteractionStyle::default()
        }
        .into();
        input_component.style_override = true;
        {
            let l = Arc::make_mut(&mut input_component.style.layout);
            l.border_width = Some(0.0);
            l.theme.border_width = None;
            l.align_self = Some(AlignSpec::Stretch);
            l.min_height = None;
            l.padding_left = Some(LengthSpec::Px(0.0));
            l.padding_right = Some(LengthSpec::Px(0.0));
            l.flex_grow = Some(1.0);
            l.flex_shrink = Some(1.0);
            l.min_width = Some(LengthSpec::Px(f32::default()));
        }
        let mut field = widget(input_component)
            .node_ref(input_ref)
            .value(query)
            .placeholder(move || placeholder.get())
            .label(move || Some(accessible_name.get()))
            .disabled(move || disabled_field.lock().unwrap().get())
            .on(move |changed: &TextChanged| {
                let next = changed.value.as_str().to_owned();
                if query.get_untracked() != next {
                    query.set(next.clone());
                }
                if let Some(cb) = &change_cb
                    && let Ok(mut f) = cb.lock()
                {
                    f(next);
                }
            });

        if let Some(key) = input_key {
            field = field.key(key);
        }

        if let Some(submit_cb) = on_submit {
            field = field.on(move |submitted: &TextSubmitted| {
                if let Ok(mut f) = submit_cb.lock() {
                    f(submitted.value.clone());
                }
            });
        }

        let clear_button = when(
            move || !query.get().is_empty() && !disabled.lock().unwrap().get(),
            move || {
                let clear_cb = clear_cb.clone();
                let clear_lbl = Arc::clone(&clear_label);
                let button = icon_button(Icons::Close, move || clear_lbl.lock().unwrap().get())
                    .compact(true)
                    .on_activate(move || {
                        query.set(String::new());
                        if let Some(cb) = &clear_cb
                            && let Ok(mut f) = cb.lock()
                        {
                            f(String::new());
                        }
                    });
                match &clear_key {
                    Some(key) => button.key(key.clone()),
                    None => button,
                }
            },
        );

        let mut outer = Stack::row(f32::default())
            .hittable()
            .width(LengthSpec::Fill)
            .gap_step(SpacingStep::Xs)
            .align(AlignSpec::Center)
            .padding_step(SpacingStep::Sm, SpacingStep::Xxs)
            .radius(radius)
            .surface(SemanticColorRole::Subtle)
            .border(SemanticColorRole::Border, nana_ui_core::HAIRLINE);
        outer
            .style_mut()
            .set_control_height(Some(ControlHeight::Min(size)));
        if let Some(style) = shell_style {
            style(outer.style_mut());
        }
        let resting_border = outer
            .style_ref()
            .border_role()
            .unwrap_or(SemanticColorRole::Border);
        let resting_background_mix = outer.style_ref().interaction.base.background_mix;

        widget(outer)
            .on(move |focus: &FocusWithinChanged| {
                focus_within.set(focus.focused);
            })
            .on(move |hover: &PointerHoverChanged| {
                hovered.set(hover.hovered);
            })
            .bind(move |stack| {
                let recipe = theme.with(|t| *t.recipes().input());
                let is_disabled = disabled_outer.lock().unwrap().get();
                let is_focused = !is_disabled && focus_within.get();
                let is_hovered = !is_disabled && hovered.get();
                let (border_role, bg_mix) = if is_focused {
                    (
                        recipe.field.focus_border,
                        Some(recipe.field.focus_background_mix),
                    )
                } else if is_hovered {
                    (recipe.field.hover_border, resting_background_mix)
                } else {
                    (resting_border, resting_background_mix)
                };
                let style = stack.style_mut();
                style.set_border(Some(border_role));
                style.interaction.base.background_mix = bg_mix;
            })
            .children((leading, field, clear_button))
            .build(vb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::signal;
    use crate::{AppContext, DocumentId, LayoutViewport};

    #[test]
    fn search_input_shows_clear_button_only_when_non_empty_and_clears_query() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let query = signal(String::new());
        let input_ref = node_ref();
        let view = cx
            .mount_view_root(document, move || {
                search_input(query)
                    .placeholder("Filter...")
                    .clear_label("Clear search")
                    .node_ref(input_ref)
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
            .unwrap();

        let root = view.roots()[0];
        let a11y_empty = cx.world().project_accessibility(document);
        assert!(
            !a11y_empty
                .iter()
                .any(|n| n.label.as_deref() == Some("Clear search")),
            "clear button hidden when query is empty"
        );

        query.set("avatar".into());
        cx.flush_reactive().unwrap();
        let a11y_filled = cx.world().project_accessibility(document);
        let clear_node = a11y_filled
            .iter()
            .find(|n| n.label.as_deref() == Some("Clear search"))
            .expect("clear button mounted when query is non-empty")
            .id;

        cx.activate_node(clear_node).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(query.get_untracked(), "");
        let _ = root;
    }

    #[test]
    fn search_input_strips_inner_chrome_and_paints_single_focus_border_on_outer_stack() {
        use crate::view::controls::button;

        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let query = signal(String::new());
        let input_ref = node_ref();
        let outside_ref = node_ref();
        let _view = cx
            .mount_view_root(document, move || {
                crate::view::controls::column().children((
                    search_input(query)
                        .placeholder("Search...")
                        .node_ref(input_ref)
                        .into_any(),
                    button("Outside").node_ref(outside_ref).into_any(),
                ))
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(320.0, 120.0))
            .unwrap();

        let inner = input_ref.get_untracked().expect("inner TextInput id");
        let outer = cx.world().parent_id(inner).expect("outer Stack id");
        let outside = outside_ref.get_untracked().expect("outside Button id");

        let outer_style = cx.world().node_style(outer).unwrap();
        assert_eq!(outer_style.border_role(), Some(SemanticColorRole::Border));
        assert_eq!(
            outer_style.layout.border_width,
            Some(nana_ui_core::HAIRLINE)
        );

        let inner_style = cx.world().node_style(inner).unwrap();
        assert_eq!(inner_style.background_role(), None);
        assert_eq!(inner_style.border_role(), None);
        assert_eq!(inner_style.shape_role(), None);
        assert_eq!(inner_style.radius_tier(), None);
        assert_eq!(inner_style.layout.border_width, Some(0.0));
        assert_eq!(inner_style.interaction.hovered.border, None);
        assert_eq!(inner_style.interaction.focused.border, None);
        assert_eq!(inner_style.interaction.focused.background_mix, None);

        assert!(cx.focus_node(document, inner).unwrap());
        cx.flush_reactive().unwrap();

        let outer_focused = cx.world().node_style(outer).unwrap();
        assert_eq!(
            outer_focused.border_role(),
            Some(SemanticColorRole::BorderStrong)
        );
        assert_eq!(
            outer_focused.interaction.base.background_mix,
            Some(
                nana_ui_core::InputRecipe::DEFAULT
                    .field
                    .focus_background_mix
            )
        );

        let inner_focused = cx.world().node_style(inner).unwrap();
        assert_eq!(inner_focused.border_role(), None);
        assert_eq!(inner_focused.background_role(), None);

        assert!(cx.focus_node(document, outside).unwrap());
        cx.flush_reactive().unwrap();

        let outer_blurred = cx.world().node_style(outer).unwrap();
        assert_eq!(outer_blurred.border_role(), Some(SemanticColorRole::Border));
    }

    /// An application's own look (a capsule on the surface, inside a soft
    /// hairline) is the shell restyled, and its field and clear button are
    /// found by the keys it gave them.
    #[test]
    fn the_shell_takes_a_radius_and_a_style_and_the_parts_take_keys() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let query = signal(String::from("avatar"));
        let input_ref = node_ref();
        let view = cx
            .mount_view_root(document, move || {
                search_input(query)
                    .radius(RadiusTier::Full)
                    .shell_style(|style| {
                        style.set_background(Some(SemanticColorRole::Surface));
                        style.set_border(Some(SemanticColorRole::BorderSoft));
                    })
                    .input_key("settings-search-input")
                    .clear_key("settings-search-clear")
                    .clear_label("Clear search")
                    .node_ref(input_ref)
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
            .unwrap();

        let shell = view.roots()[0];
        let inner = input_ref.get_untracked().expect("inner TextInput id");
        let style = cx.world().node_style(shell).unwrap();
        assert_eq!(style.radius_tier(), Some(RadiusTier::Full));
        assert_eq!(style.background_role(), Some(SemanticColorRole::Surface));
        assert_eq!(
            style.border_role(),
            Some(SemanticColorRole::BorderSoft),
            "the style's border is the resting one"
        );
        assert_eq!(style.layout.border_width, Some(nana_ui_core::HAIRLINE));

        assert_eq!(
            cx.resolve_assembly_path(shell, "settings-search-input"),
            Some(inner)
        );
        let clear = cx
            .resolve_assembly_path(shell, "settings-search-clear")
            .expect("the clear button under its key");
        assert_eq!(
            cx.world().accessibility(clear).unwrap().label.as_deref(),
            Some("Clear search")
        );
        assert_eq!(
            cx.assembly_path(clear)
                .as_deref()
                .and_then(|path| path.rsplit(crate::ASSEMBLY_PATH_SEPARATOR).next()),
            Some("settings-search-clear")
        );

        assert!(cx.focus_node(document, inner).unwrap());
        cx.flush_reactive().unwrap();
        assert_eq!(
            cx.world().node_style(shell).unwrap().border_role(),
            Some(SemanticColorRole::BorderStrong)
        );
        assert_eq!(
            cx.world()
                .node_style(shell)
                .unwrap()
                .interaction
                .base
                .background_mix,
            Some(
                nana_ui_core::InputRecipe::DEFAULT
                    .field
                    .focus_background_mix
            )
        );
        cx.activate_node(clear).unwrap();
        cx.flush_reactive().unwrap();
        assert_eq!(query.get_untracked(), "");
    }
    #[test]
    fn icon_size_sets_the_leading_glyphs_box() {
        let document = DocumentId::new(1).unwrap();
        let mut cx = AppContext::new();
        let query = signal(String::new());
        let input_ref = node_ref();
        let _view = cx
            .mount_view_root(document, move || {
                search_input(query)
                    .icon_size(14.0)
                    .node_ref(input_ref)
                    .into_any()
            })
            .unwrap();
        cx.flush_reactive().unwrap();
        cx.layout_document(document, LayoutViewport::new(320.0, 80.0))
            .unwrap();
        let inner = input_ref.get_untracked().unwrap();
        let outer = cx.world().parent_id(inner).unwrap();
        let glyph = cx.world().node(outer).unwrap().children[0];
        let bounds = cx.world().node_viewport_bounds(glyph).unwrap();
        assert_eq!([bounds.width, bounds.height], [14.0, 14.0]);
    }
}
