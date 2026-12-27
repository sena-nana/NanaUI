#![allow(unused_imports)]
use std::sync::Arc;

use super::super::ComponentView;
use super::super::component_view::{
    TextFieldProjection, apply_input_recipe, compact_icon_style, control_layout,
    format_range_value, project_common, project_text_field, shared_label, text_area_footer_extent,
    text_field_style, tool_box, with_unit,
};
use super::super::events::*;
use crate::layout_edits::{LayoutEdit, LengthBits, StackPreset, edit_layout};
use crate::{
    AccessibilityRole, AccessibilityState, HighlightRequest, InteractionState, MutationQueue,
    NodeKind, NodeStyle, OverlayHostState, ScrollOffset, SemanticPaint, StableNodeId, TextCodeFold,
    TextColorSwatchSpan, TextCompletion, TextContent, TextDiagnosticSpan, TextEditorRenderOptions,
    TextGitMark, TextHorizontalAlignment, TextHover, TextInlay, TextInputState, TextMatchSpan,
    TextSignatureHelp, TextVerticalAlignment, UiWorld,
};
use crate::{AppContext, Entity};

#[derive(Clone, PartialEq)]
pub struct TextInput {
    pub state: TextInputState,
    pub max_length: Option<usize>,
    /// Show committed Unicode scalar count and this display-only limit.
    pub character_counter: Option<usize>,
    pub label: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    pub placeholder: Arc<str>,
    pub size: nana_ui_core::ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub read_only: bool,
    /// Draw a bullet for each grapheme and keep the value out of copy, cut,
    /// the accessibility tree and `Debug` output; see the builder of the same name.
    pub secure: bool,
    pub invalid: bool,
    /// Clear focus from this field when Enter submits (`TextSubmitted`).
    pub blur_on_submit: bool,
    /// Focus this field in place and select all text when it is mounted into
    /// a visible subtree (used by inline-edit / rename fields).
    pub focus_and_select_on_mount: bool,
    pub style: NodeStyle,
    pub highlight: Option<HighlightRequest>,
    #[doc(hidden)]
    pub style_override: bool,
}

/// As derived, except that a secure field's text is left out: a logged
/// component must not print a password.
impl std::fmt::Debug for TextInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            state,
            max_length,
            character_counter,
            label,
            accessible_description,
            placeholder,
            size,
            disabled,
            loading,
            read_only,
            secure,
            invalid,
            blur_on_submit,
            focus_and_select_on_mount,
            style,
            highlight,
            style_override,
        } = self;
        let mut out = f.debug_struct("TextInput");
        if *secure {
            out.field("state", &format_args!("<secure>"));
        } else {
            out.field("state", state);
        }
        out.field("max_length", max_length)
            .field("character_counter", character_counter)
            .field("label", label)
            .field("accessible_description", accessible_description)
            .field("placeholder", placeholder)
            .field("size", size)
            .field("disabled", disabled)
            .field("loading", loading)
            .field("read_only", read_only)
            .field("secure", secure)
            .field("invalid", invalid)
            .field("blur_on_submit", blur_on_submit)
            .field("focus_and_select_on_mount", focus_and_select_on_mount)
            .field("style", style)
            .field("highlight", highlight)
            .field("style_override", style_override)
            .finish()
    }
}

impl TextInput {
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            state: TextInputState::new(Into::<String>::into(value)),
            max_length: None,
            character_counter: None,
            label: None,
            accessible_description: None,
            placeholder: Arc::from(""),
            size: nana_ui_core::ControlSize::Medium,
            disabled: false,
            loading: false,
            read_only: false,
            secure: false,
            invalid: false,
            blur_on_submit: false,
            focus_and_select_on_mount: false,
            style: text_field_style(false),
            highlight: None,
            style_override: false,
        }
    }

    /// Color committed text with the registered `"highlight"` presenter.
    pub fn highlight(mut self, language: impl Into<Arc<str>>) -> Self {
        self.highlight = Some(HighlightRequest::highlight(language));
        self
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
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

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn placeholder(mut self, placeholder: impl Into<Arc<str>>) -> Self {
        self.placeholder = placeholder.into();
        self
    }

    /// Replace host-owned outer layout while retaining TextInput semantic
    /// paint and interaction states.
    /// Supply the whole box. Design intent that writes into the box
    /// (`control_height`, `control_padding_x`, `radius`, `shape`) is dropped:
    /// replacing the layout used to wipe those defaults when they were baked
    /// into it, and a caller who hands over a complete box owns its height,
    /// inset and corners.
    pub fn layout(mut self, layout: Arc<nana_ui_core::LayoutStyle>) -> Self {
        let paint_colors = self.style.layout.paint_colors.clone();
        self.style.layout = layout;
        if self.style.layout.paint_colors.is_shared_default() && !paint_colors.is_shared_default() {
            Arc::make_mut(&mut self.style.layout).paint_colors = paint_colors;
        }
        self.style.set_control_height(None);
        self.style.set_control_padding_x(None);
        self.style.clear_corners();
        self
    }

    pub fn size(mut self, size: nana_ui_core::ControlSize) -> Self {
        self.size = size;
        // The step, not the pixels: the installed metrics decide the height.
        self.style
            .set_control_height(Some(nana_ui_core::ControlHeight::Min(size)));
        self.style.set_control_padding_x(Some(size.into()));
        let layout = Arc::make_mut(&mut self.style.layout);
        layout.font_size = Some(size.text_size());
        layout.theme.control_typography(size);
        layout.line_height = Some(nana_ui_core::LineHeightSpec::Absolute(size.line_height()));
        self
    }

    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    pub fn read_only(mut self, read_only: bool) -> Self {
        self.read_only = read_only;
        self
    }

    /// Mask the field, as `<input type="password">` does: every grapheme,
    /// preedit included, is drawn as a bullet, copy and cut do nothing, word
    /// moves and double clicks take the whole value, and assistive technology
    /// hears a password field without its text. The value, its events and
    /// undo are unchanged. Switching it back and forth, for a "show password"
    /// button, keeps the value, the selection and the focus.
    pub fn secure(mut self, secure: bool) -> Self {
        self.secure = secure;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    /// Clear focus from this field after Enter emits [`TextSubmitted`].
    pub fn blur_on_submit(mut self, blur: bool) -> Self {
        self.blur_on_submit = blur;
        self
    }

    /// Focus this field in place and select all its text once mounted into a
    /// visible subtree.
    pub fn focus_and_select_on_mount(mut self, enabled: bool) -> Self {
        self.focus_and_select_on_mount = enabled;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self.style_override = true;
        self
    }

    /// Limit user edits to UTF-16 code units, as HTML `maxlength` does.
    /// Programmatic initial/state values are preserved even when longer.
    /// Existing over-limit values may be shortened or replaced without growth.
    /// IME preedit is unrestricted; only its committed text is limited.
    pub fn max_length(mut self, limit: usize) -> Self {
        self.max_length = Some(limit);
        self
    }

    /// Display `count/limit` inside the trailing edge of the field.
    /// Counts committed Unicode scalar values (`chars`), excluding IME preedit.
    /// This does not restrict edits or submission; `max_length` is independent.
    pub fn character_counter(mut self, limit: usize) -> Self {
        self.character_counter = Some(limit);
        self
    }

    pub(crate) fn accepts_edit_value(&self, value: &str) -> bool {
        crate::text_input_limit::accepts_value(&self.state.value, value, self.max_length)
    }

    pub fn replace_selection(&mut self, text: &str) -> bool {
        crate::text_input_limit::replace(&mut self.state, text, self.max_length, false)
    }

    pub(crate) fn commit_limited_ime(&mut self, text: &str) -> bool {
        crate::text_input_limit::replace(&mut self.state, text, self.max_length, true)
    }
}

const TEXT_INPUT_EMPTY_POINTER_OPS: crate::framework::PointerOps =
    crate::framework::PointerOps::EMPTY;

impl ComponentView for TextInput {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::TEXT_INPUT.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        editable: Some(&crate::framework::Editable::<Self>::EDITOR_HOOKS),
        pointer_ops: Some(&crate::framework::PointerOps {
            close_text_atom: Some(AppContext::close_focused_text_atom),
            ..TEXT_INPUT_EMPTY_POINTER_OPS
        }),
        ..crate::TypeBehavior::NONE
    };

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    /// Equal host values preserve the editing selection. A different value uses
    /// the supplied selection (`TextInput::new` places its caret at the end).
    fn reconcile(&mut self, mut next: Self) {
        if self.state.value == next.state.value {
            next.state = self.state.clone();
        }
        *self = next;
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "input".into(),
        }
    }

    fn wants_recipe_reproject() -> bool {
        true
    }

    fn recipe_dependency_mask() -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_INPUT
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let visual = crate::TextInputVisual {
            placeholder: Arc::clone(&self.placeholder),
            size: self.size,
            secure: self.secure,
            invalid: self.invalid,
            steppers: false,
            character_counter: self.character_counter,
            diagnostics: Arc::from([]),
            matches: Arc::from([]),
            color_swatches: Arc::from([]),
            atoms: Arc::from([]),
            line_numbers: false,
            indent_guides: None,
            folds: Arc::from([]),
            git_marks: Arc::from([]),
            editor_options: TextEditorRenderOptions::default(),
        };
        if world.text_input_visual_ref(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let node_theme = world.node_theme(id);
        let mut effective_style = self.style.clone();
        apply_input_recipe(
            &mut effective_style,
            node_theme.recipes().input(),
            false,
            self.invalid,
            self.style_override,
            node_theme,
        );
        project_text_field(
            id,
            world,
            mutations,
            TextFieldProjection {
                state: &self.state,
                label: &self.label,
                disabled: self.disabled || self.loading,
                busy: self.loading,
                editable: !self.disabled && !self.loading && !self.read_only,
                invalid: self.invalid,
                multiline: false,
                style: &effective_style,
                highlight: self.highlight.as_ref(),
                description: self.accessible_description.clone(),
            },
        );
    }
}

impl UiWorld {
    /// Returns a cloned copy of `id`'s [`crate::TextInputVisual`] when attached.
    pub fn text_input_visual(&self, id: StableNodeId) -> Option<crate::TextInputVisual> {
        self.widget_visual_as::<crate::TextInputVisual>(id).cloned()
    }

    /// Returns a typed reference to `id`'s [`crate::TextInputVisual`] without cloning.
    pub(crate) fn text_input_visual_ref(
        &self,
        id: StableNodeId,
    ) -> Option<&crate::TextInputVisual> {
        self.widget_visual_as::<crate::TextInputVisual>(id)
    }

    /// Derives public [`crate::TextInputGeometry`] in page coordinates (including
    /// cursor blinking state untouched for IME/hit callers; paint hides blink).
    pub fn text_input_geometry(&self, id: StableNodeId) -> Option<crate::TextInputGeometry> {
        self.query_visual_geometry::<crate::TextInputVisual, _>(
            id,
            true,
            None,
            true,
            |visual, style| visual.geometry_for(self, id, style?),
        )
    }

    pub(crate) fn local_text_overlay_panels(
        &self,
        id: StableNodeId,
    ) -> Option<[Option<crate::LayoutBox>; 3]> {
        let geometry = self.query_visual_geometry::<crate::TextInputVisual, _>(
            id,
            true,
            Some(id),
            false,
            |visual, style| visual.geometry_for(self, id, style?),
        )?;
        Some([
            geometry.completion_popup.map(|popup| popup.panel),
            geometry.hover_popup.map(|popup| popup.panel),
            geometry.signature_popup.map(|popup| popup.panel),
        ])
    }
}
