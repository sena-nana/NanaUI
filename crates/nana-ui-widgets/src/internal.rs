#![allow(dead_code)]

use std::cell::RefCell;
use std::sync::Arc;

use crate::NumberFieldSpec;
use nana_ui_core::{
    AlignSpec, CompiledTheme, ControlHeight, ControlPadding, ControlSize, FlexWrap, InputRecipe,
    LayoutStyle, LengthSpec, LineHeightSpec, OverflowSpec, SemanticColorRole, ShapeRole,
    StatusRecipe, StatusTone, ThemeMetrics, ThemeToken, UI_METRICS, WhiteSpaceSpec,
};
use nana_ui_runtime::__framework::theme_intent;
use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, HighlightRequest, InteractionState, InteractionStyle,
    MediaTimeMapping, MutationQueue, NodeStyle, SemanticPaint, StableNodeId, TextInputState,
    TextVerticalAlignment, UiWorld,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct LengthBits(u8, u32, u32);

impl LengthBits {
    pub(crate) fn of(spec: LengthSpec) -> Option<Self> {
        Some(match spec {
            LengthSpec::Px(value) => Self(1, value.to_bits(), 0),
            LengthSpec::Percent(value) => Self(2, value.to_bits(), 0),
            LengthSpec::Em(value) => Self(3, value.to_bits(), 0),
            LengthSpec::Rem(value) => Self(4, value.to_bits(), 0),
            LengthSpec::PercentOffset { offset_q7, percent } => {
                Self(5, percent.to_bits(), offset_q7 as i32 as u32)
            }
            LengthSpec::Calc(_) => {
                if let Some((em, offset_px)) = spec.as_em_offset() {
                    Self(6, em.to_bits(), offset_px.to_bits())
                } else if let Some((rem, offset_px)) = spec.as_rem_offset() {
                    Self(7, rem.to_bits(), offset_px.to_bits())
                } else {
                    return None;
                }
            }
            LengthSpec::Fill => Self(8, 0, 0),
            LengthSpec::Shrink => Self(9, 0, 0),
            LengthSpec::Auto => Self(10, 0, 0),
            LengthSpec::MinContent => Self(11, 0, 0),
            LengthSpec::MaxContent => Self(12, 0, 0),
            LengthSpec::FitContent => Self(13, 0, 0),
            LengthSpec::Viewport { .. } => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum StackPreset {
    Row,
    FillRow,
    Column,
    FillColumn,
    Bar,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LayoutEdit {
    StackPreset(StackPreset, u32),
    Width(LengthBits),
    Height(LengthBits),
    MinWidth(LengthBits),
    MinHeight(LengthBits),
    MaxWidth(u32),
    Grow(u32),
    Shrink(u32),
    Gap(u32),
    Align(AlignSpec),
    Wrap(FlexWrap),
}

const REMEMBERED: usize = 16;

struct Remembered {
    from: Arc<LayoutStyle>,
    edit: LayoutEdit,
    to: Arc<LayoutStyle>,
}

#[derive(Default)]
struct Memo {
    remembered: [Option<Remembered>; REMEMBERED],
    next: usize,
    seen: [Option<(Arc<LayoutStyle>, LayoutEdit)>; REMEMBERED],
    next_seen: usize,
}

thread_local! {
    static MEMO: RefCell<Memo> = RefCell::default();
}

pub(crate) fn edit_layout(
    layout: &mut Arc<LayoutStyle>,
    edit: LayoutEdit,
    apply: impl FnOnce(&mut LayoutStyle),
) {
    if let Some(unique) = Arc::get_mut(layout) {
        apply(unique);
        return;
    }
    MEMO.with(|memo| {
        let mut memo = memo.borrow_mut();
        let kept = memo
            .remembered
            .iter()
            .flatten()
            .find(|kept| kept.edit == edit && Arc::ptr_eq(&kept.from, layout));
        if let Some(kept) = kept {
            let to = Arc::clone(&kept.to);
            *layout = to;
            return;
        }
        let from = Arc::clone(layout);
        apply(Arc::make_mut(layout));
        let seen = memo.seen.iter_mut().find(|seen| {
            seen.as_ref()
                .is_some_and(|(seen, seen_edit)| *seen_edit == edit && Arc::ptr_eq(seen, &from))
        });
        match seen {
            Some(slot) => {
                *slot = None;
                let next = memo.next;
                memo.remembered[next] = Some(Remembered {
                    from,
                    edit,
                    to: Arc::clone(layout),
                });
                memo.next = (next + 1) % REMEMBERED;
            }
            None => {
                let next = memo.next_seen;
                memo.seen[next] = Some((from, edit));
                memo.next_seen = (next + 1) % REMEMBERED;
            }
        }
    });
}

pub(crate) fn status_tone_role(tone: StatusTone) -> SemanticColorRole {
    StatusRecipe::DEFAULT.role(tone)
}

#[cfg(feature = "rich-text")]
pub(crate) fn authored_paint(
    paint: Option<nana_ui_core::PaintColor>,
) -> Option<nana_ui_core::PaintColor> {
    paint.filter(|paint| !paint.is_theme_dynamic())
}

pub(crate) fn fill_layout(style: &NodeStyle) -> NodeStyle {
    let mut style = style.clone();
    let layout = Arc::make_mut(&mut style.layout);
    if layout.width.is_none() {
        layout.width = Some(LengthSpec::Fill);
    }
    if layout.height.is_none() {
        layout.height = Some(LengthSpec::Fill);
    }
    style
}

pub(crate) fn finite_opacity(opacity: f32) -> f32 {
    if opacity.is_finite() {
        opacity.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

pub(crate) fn finite_radius(radius: f32) -> f32 {
    if radius.is_finite() {
        radius.max(0.0)
    } else {
        0.0
    }
}

pub(crate) fn project_media_time(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    mapping: Option<MediaTimeMapping>,
) {
    if world.media_time_mapping(id) != mapping.as_ref() {
        mutations.set_media_time(id, mapping);
    }
}

pub(crate) fn shared_label(shared: &mut Option<Arc<str>>, text: &str) -> Arc<str> {
    Arc::clone(shared.get_or_insert_with(|| Arc::from(text)))
}

pub(crate) fn replace_padding_xy(layout: &mut LayoutStyle, x: f32, y: f32) {
    layout.padding = None;
    if !layout.logical_edges.is_shared_default() {
        layout.logical_edges.padding = Default::default();
    }
    layout.padding_left = Some(LengthSpec::Px(x.max(0.0)));
    layout.padding_right = layout.padding_left;
    layout.padding_top = Some(LengthSpec::Px(y.max(0.0)));
    layout.padding_bottom = layout.padding_top;
}

static CONTROL_LAYOUT: std::sync::LazyLock<Arc<LayoutStyle>> = std::sync::LazyLock::new(|| {
    let mut theme = nana_ui_core::ThemeLayout::default();
    theme.control_typography(ControlSize::Medium);
    theme.border_width = Some(ThemeToken::Border(nana_ui_core::BorderWidth::Hairline).into());
    Arc::new(LayoutStyle {
        theme: theme.into(),
        border_width: Some(nana_ui_core::HAIRLINE),
        ..LayoutStyle::default()
    })
});

pub(crate) fn control_layout() -> Arc<LayoutStyle> {
    Arc::clone(&CONTROL_LAYOUT)
}

pub(crate) fn range_field_style() -> NodeStyle {
    let mut layout = LayoutStyle::default();
    layout.theme.control_typography(ControlSize::Medium);
    theme_intent::weight(&mut layout, nana_ui_core::TextWeight::Medium);
    NodeStyle {
        layout: Arc::new(layout),
        interaction: InteractionStyle {
            base: SemanticPaint {
                background: Some(SemanticColorRole::Accent),
                border: Some(SemanticColorRole::BorderStrong),
                ..SemanticPaint::default()
            },
            hovered: SemanticPaint {
                background: Some(SemanticColorRole::AccentStrong),
                ..SemanticPaint::default()
            },
            disabled: SemanticPaint {
                background: Some(SemanticColorRole::Faint),
                border: Some(SemanticColorRole::Border),
                ..SemanticPaint::default()
            },
            ..InteractionStyle::default()
        }
        .into(),
        ..NodeStyle::default()
    }
}

pub(crate) fn text_field_style(multiline: bool) -> NodeStyle {
    let mut layout = (*control_layout()).clone();
    layout.width = Some(LengthSpec::Percent(100.0));
    layout.overflow_x = OverflowSpec::Hidden;
    layout.overflow_y = OverflowSpec::Hidden;
    if multiline {
        layout.theme.line_height = None;
        layout.line_height = Some(LineHeightSpec::Relative(1.45));
        layout.min_height = Some(LengthSpec::Px(
            ControlSize::Medium.height_in(UI_METRICS) * 3.0,
        ));
    } else {
        layout.line_height = Some(LineHeightSpec::Absolute(ControlSize::Medium.line_height()));
        layout.white_space = WhiteSpaceSpec::Nowrap;
    }
    NodeStyle {
        layout: Arc::new(layout),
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
        text_vertical_alignment: if multiline {
            TextVerticalAlignment::Top
        } else {
            TextVerticalAlignment::Center
        },
        ..NodeStyle::default()
    }
    .with_background(Some(SemanticColorRole::Background))
    .with_border_role(Some(SemanticColorRole::Border))
    .with_shape(Some(ShapeRole::Field))
    .with_control_height((!multiline).then_some(ControlHeight::Min(ControlSize::Medium)))
    .with_control_padding_x(Some(ControlPadding::Field))
    .with_control_padding_y(multiline.then_some(ControlPadding::Field))
}

pub(crate) fn apply_input_recipe(
    style: &mut NodeStyle,
    recipe: &InputRecipe,
    multiline: bool,
    invalid: bool,
    style_override: bool,
    theme: &CompiledTheme,
) {
    if style_override {
        return;
    }
    style.set_background(Some(recipe.field.background));
    style.set_foreground(Some(recipe.field.foreground));
    apply_field_states(style, &recipe.field, invalid);
    if multiline {
        let layout = Arc::make_mut(&mut style.layout);
        if layout.theme.line_height.is_none()
            && (layout.line_height.is_none()
                || layout.line_height
                    == Some(LineHeightSpec::Relative(
                        InputRecipe::DEFAULT.multiline_line_height,
                    )))
        {
            layout.line_height = Some(LineHeightSpec::Relative(recipe.multiline_line_height));
        }
        let default_min_h = ControlSize::Medium.height_in(UI_METRICS)
            * InputRecipe::DEFAULT.multiline_height_factor;
        if layout.min_height == Some(LengthSpec::Px(default_min_h)) {
            layout.min_height = Some(LengthSpec::Px(
                ControlSize::Medium.height_in(theme.metrics()) * recipe.multiline_height_factor,
            ));
        }
    }
}

pub(crate) fn apply_field_states(
    style: &mut NodeStyle,
    field: &nana_ui_core::FieldChrome,
    invalid: bool,
) {
    let edge = |role| Some(if invalid { field.invalid_border } else { role });
    style.set_border(edge(field.border));
    style.interaction.hovered.border = edge(field.hover_border);
    style.interaction.focused.border = edge(field.focus_border);
    style.interaction.focused.background_mix = Some(field.focus_background_mix);
    style.interaction.disabled = nana_ui_runtime::SemanticPaint {
        foreground: Some(field.disabled_foreground),
        background: Some(field.disabled_background),
        border: Some(field.disabled_border),
        ..nana_ui_runtime::SemanticPaint::default()
    };
}

pub(crate) fn apply_field_frame(
    style: &mut NodeStyle,
    field: &nana_ui_core::FieldChrome,
    disabled: bool,
    focus_within: bool,
    invalid: bool,
) {
    if disabled {
        style.set_background(Some(field.disabled_background));
        style.set_border(Some(field.disabled_border));
        style.interaction.base.background_mix = None;
    } else if focus_within {
        style.set_border(Some(field.focus_border));
        style.interaction.base.background_mix = Some(field.focus_background_mix);
    }
    if invalid {
        style.set_border(Some(field.invalid_border));
    }
}

pub(crate) fn clamp_insets_into(
    insets: nana_ui_runtime::PanelInsets,
    viewport: nana_ui_runtime::LayoutBox,
) -> nana_ui_runtime::PanelInsets {
    let w = viewport.width.max(0.0);
    let h = viewport.height.max(0.0);
    let top = insets.top.max(0.0).min(h);
    let left = insets.left.max(0.0).min(w);
    nana_ui_runtime::PanelInsets {
        top,
        right: insets.right.max(0.0).min((w - left).max(0.0)),
        bottom: insets.bottom.max(0.0).min((h - top).max(0.0)),
        left,
    }
}

pub(crate) struct TextFieldProjection<'a> {
    pub(crate) state: &'a TextInputState,
    pub(crate) label: &'a Option<Arc<str>>,
    pub(crate) disabled: bool,
    pub(crate) busy: bool,
    pub(crate) editable: bool,
    pub(crate) invalid: bool,
    pub(crate) multiline: bool,
    pub(crate) style: &'a NodeStyle,
    pub(crate) highlight: Option<&'a HighlightRequest>,
    pub(crate) numeric: Option<(f64, NumberFieldSpec)>,
    pub(crate) description: Option<Arc<str>>,
}

pub(crate) fn project_text_field(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    field: TextFieldProjection<'_>,
) {
    match world.text_input(id) {
        Some(current)
            if current.value_shared() == field.state.value
                && current.additional_selections == field.state.additional_selections =>
        {
            if current.selection != field.state.selection {
                mutations.set_text_selection(id, field.state.selection);
            }
        }
        _ => mutations.set_text_input(id, Some(field.state.clone())),
    }
    if world.highlight_request(id) != field.highlight {
        mutations.set_highlight_request(id, field.highlight.cloned());
    }
    if !field.editable && world.ime(id).is_some() {
        mutations.set_ime(id, None);
    }
    project_common(
        id,
        world,
        mutations,
        field.style,
        InteractionState {
            pointer_events: !field.disabled,
            focusable: !field.disabled,
        },
        AccessibilityState {
            role: AccessibilityRole::TextInput,
            label: field.label.clone(),
            disabled: field.disabled,
            busy: field.busy,
            invalid: field.invalid,
            multiline: field.multiline,
            editable: field.editable,
            numeric_minimum: field.numeric.and_then(|(_, spec)| spec.minimum),
            numeric_maximum: field.numeric.and_then(|(_, spec)| spec.maximum),
            numeric_step: field.numeric.map(|(_, spec)| spec.effective_step()),
            numeric_value: field.numeric.map(|(value, _)| value),
            description: field.description,
            ..AccessibilityState::default()
        },
    );
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct MediaBoundBar(pub(crate) Option<f64>);

#[derive(Debug, Clone, Copy)]
pub(crate) struct RichTextPressTag;

pub(crate) fn text_area_footer_extent(counter: bool, action: bool, metrics: ThemeMetrics) -> f32 {
    nana_ui_runtime::__framework::view_components::text_area_footer_extent(counter, action, metrics)
}
