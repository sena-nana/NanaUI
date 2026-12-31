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
use nana_ui_core::{SemanticColorMix, SemanticColorRole};

fn checkbox_style() -> NodeStyle {
    checkbox_style_for(nana_ui_core::ControlSize::Medium)
}

fn checkbox_style_for(size: nana_ui_core::ControlSize) -> NodeStyle {
    let mut layout = nana_ui_core::LayoutStyle::default();
    layout.theme.control_typography(size);
    crate::theme_intent::weight(&mut layout, nana_ui_core::TextWeight::Regular);
    NodeStyle {
        layout: Arc::new(layout),
        interaction: crate::InteractionStyle {
            selected: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Accent),
                border: Some(nana_ui_core::SemanticColorRole::Accent),
                ..SemanticPaint::default()
            },
            selected_hovered: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::AccentStrong),
                border: Some(nana_ui_core::SemanticColorRole::AccentStrong),
                ..SemanticPaint::default()
            },
            selected_pressed: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Active),
                border: Some(nana_ui_core::SemanticColorRole::AccentStrong),
                ..SemanticPaint::default()
            },
            hovered: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Hover),
                border: Some(nana_ui_core::SemanticColorRole::BorderStrong),
                ..SemanticPaint::default()
            },
            pressed: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Active),
                border: Some(nana_ui_core::SemanticColorRole::AccentStrong),
                ..SemanticPaint::default()
            },
            // Both of these already draw their own ring around the indicator
            // rather than the row, which is the right target for a 16px box in a
            // 380px row — so they take the colour and keep the ring, instead of
            // washing the whole row.
            focused: SemanticPaint::FOCUS_BORDER,
            disabled: SemanticPaint {
                foreground: Some(nana_ui_core::SemanticColorRole::Muted),
                background: Some(nana_ui_core::SemanticColorRole::Subtle),
                border: Some(nana_ui_core::SemanticColorRole::Border),
                ..SemanticPaint::default()
            },
            ..crate::InteractionStyle::default()
        }
        .into(),
        text_vertical_alignment: TextVerticalAlignment::Center,
        ..NodeStyle::default()
    }
    .with_control_height(Some(nana_ui_core::ControlHeight::Min(size)))
    .with_foreground(Some(nana_ui_core::SemanticColorRole::Text))
    .with_background(Some(nana_ui_core::SemanticColorRole::Background))
    .with_border_role(Some(nana_ui_core::SemanticColorRole::BorderStrong))
}

fn switch_style() -> NodeStyle {
    let mut layout = nana_ui_core::LayoutStyle::default();
    layout
        .theme
        .control_typography(nana_ui_core::ControlSize::Medium);
    crate::theme_intent::weight(&mut layout, nana_ui_core::TextWeight::Medium);
    NodeStyle {
        layout: Arc::new(layout),
        interaction: crate::InteractionStyle {
            hovered: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Hover),
                ..SemanticPaint::default()
            },
            pressed: SemanticPaint {
                background: Some(nana_ui_core::SemanticColorRole::Active),
                ..SemanticPaint::default()
            },
            focused: SemanticPaint::FOCUS_BORDER,
            disabled: SemanticPaint {
                foreground: Some(nana_ui_core::SemanticColorRole::Muted),
                ..SemanticPaint::default()
            },
            ..crate::InteractionStyle::default()
        }
        .into(),
        text_vertical_alignment: TextVerticalAlignment::Center,
        ..NodeStyle::default()
    }
    .with_foreground(Some(nana_ui_core::SemanticColorRole::Text))
    .with_radius(Some(nana_ui_core::RadiusTier::Sm))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Checkbox {
    pub label: String,
    /// Spoken name in place of the visible one (`aria-label`): for a box
    /// drawn without text beside the content it marks. `None` keeps the
    /// visible label.
    pub accessible_name: Option<Arc<str>>,
    pub checked: bool,
    /// Mixed state, for a parent checkbox over partially checked children.
    /// Wins over `checked` when painting and in accessibility.
    pub indeterminate: bool,
    pub size: nana_ui_core::ControlSize,
    pub disabled: bool,
    pub invalid: bool,
    pub style: NodeStyle,
}

impl Checkbox {
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            accessible_name: None,
            checked,
            indeterminate: false,
            size: nana_ui_core::ControlSize::Medium,
            disabled: false,
            invalid: false,
            style: checkbox_style(),
        }
    }

    /// See [`Self::accessible_name`](field@Self::accessible_name); an empty
    /// name is none.
    pub fn accessible_name(mut self, name: impl Into<Arc<str>>) -> Self {
        let name = name.into();
        self.accessible_name = (!name.is_empty()).then_some(name);
        self
    }

    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    pub fn size(mut self, size: nana_ui_core::ControlSize) -> Self {
        self.size = size;
        self.style = checkbox_style_for(size);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn invalid(mut self, invalid: bool) -> Self {
        self.invalid = invalid;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
}

impl ComponentView for Checkbox {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::CHECKBOX.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::toggle_checkbox),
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
            tag: "checkbox".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id) != Some(self.label.as_str()) {
            mutations.set_text(
                id,
                TextContent {
                    value: self.label.clone().into(),
                },
            );
        }
        let visual = CheckboxVisual {
            checked: self.checked,
            indeterminate: self.indeterminate,
            size: self.size,
        };
        if world.widget_visual_as::<CheckboxVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let mut effective_style = self.style.clone();
        if self.invalid {
            effective_style.set_border(Some(nana_ui_core::SemanticColorRole::Danger));
            effective_style.interaction.hovered.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
            effective_style.interaction.pressed.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
            effective_style.interaction.focused.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
            effective_style.interaction.selected.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
            effective_style.interaction.selected_hovered.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
            effective_style.interaction.selected_pressed.border =
                Some(nana_ui_core::SemanticColorRole::Danger);
        }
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
                role: AccessibilityRole::Checkbox,
                label: Some(
                    self.accessible_name
                        .clone()
                        .unwrap_or_else(|| Arc::from(self.label.as_str())),
                ),
                disabled: self.disabled,
                checked: Some(self.checked),
                mixed: self.indeterminate,
                invalid: self.invalid,
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual state for [`Checkbox`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckboxVisual {
    pub checked: bool,
    pub indeterminate: bool,
    pub size: nana_ui_core::ControlSize,
}

impl CheckboxVisual {
    fn parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        text: crate::layout_engine::Size,
    ) -> [Option<crate::layout_engine::parts::FlexPart>; 3] {
        let node_theme = world.node_theme(id);
        checkbox_parts(
            self.size
                .indicator_size_in(node_theme.typography(), node_theme.spacing()),
            self.size.indicator_gap_in(node_theme.spacing()),
            world.text(id).is_some_and(|label| !label.is_empty()),
            text,
        )
    }
}

#[cfg(test)]
impl CheckboxVisual {
    pub(crate) fn in_world(world: &UiWorld, id: StableNodeId) -> Option<&Self> {
        world.widget_visual_as::<Self>(id)
    }
}

impl crate::WidgetVisual for CheckboxVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_SHAPE)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_FAMILY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SHAPE)
    }

    fn is_document_select_target(&self) -> bool {
        true
    }

    fn text_visual_key(&self) -> Option<(std::any::TypeId, u64)> {
        let step = match self.size {
            nana_ui_core::ControlSize::Small => 1,
            nana_ui_core::ControlSize::Medium => 2,
            nana_ui_core::ControlSize::Large => 3,
        };
        Some((std::any::TypeId::of::<Self>(), step))
    }

    fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> crate::WidgetVisualContent {
        let parts = self.parts(id, world, crate::layout_engine::Size::default());
        let chrome = crate::layout_engine::parts::chrome_extent(&parts);
        crate::WidgetVisualContent {
            width: chrome.width,
            height: chrome.height,
            text: 0.0,
        }
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: crate::LayoutBox,
        content: crate::LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        let text = world.text_metrics(id).unwrap_or_default();
        let inputs = self.parts(
            id,
            world,
            crate::layout_engine::Size::new(text.width, text.height),
        );
        Some(crate::layout_engine::parts::start_row_parts(
            content,
            inputs,
            world.right_to_left(id),
        ))
    }

    fn node_text_max_width(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _layout: crate::LayoutBox,
        available_width: f32,
        available_height: f32,
    ) -> Option<f32> {
        let parts = self.parts(id, world, crate::layout_engine::Size::default());
        Some(crate::layout_engine::parts::text_budget(
            parts,
            crate::layout_engine::Size::new(available_width, available_height),
        ))
    }

    fn paint(&self, ctx: &crate::WidgetPaintCtx<'_>) -> crate::WidgetPaintOutput {
        let indicator = ctx
            .content_part(crate::LayoutPartKind::Indicator)
            .unwrap_or(crate::LayoutBox {
                width: 0.0,
                height: 0.0,
                ..ctx.content
            });
        let label_bounds = ctx
            .content_part(crate::LayoutPartKind::TextContent)
            .unwrap_or(ctx.content);
        let extent = indicator.width;
        let fg_role = ctx.theme.recipes().foreground(
            nana_ui_core::ComponentRecipeId::Checkbox,
            self.checked || self.indeterminate,
        );
        let fg = ctx.style_model.color(fg_role).as_rgba_array();
        // The style's background, border and their hover/press states are
        // the indicator's colours, painted on the indicator below. The Scene
        // paints a CSS background over the whole row even under `CssOnly`,
        // so the row keeps none of them: it would lay the page colour as a
        // strip across a card or dialog of another surface.
        let mut out = crate::WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            root_surface: Some(crate::WidgetRootSurface {
                background: Some(None),
                border_color: Some(None),
                border_width: Some(0.0),
                ..Default::default()
            }),
            ..crate::WidgetPaintOutput::new()
        };
        // The label sits where layout published the `TextContent` part,
        // beside the indicator.
        out.push(
            crate::NODE_TEXT_SLOT,
            crate::WidgetPaintOp::NodeText(crate::WidgetNodeText::at(label_bounds)),
        );
        out.push(
            3,
            crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                rect: indicator,
                fill: ctx.background_paint(),
                border: ctx
                    .border_paint()
                    .map(|color| (color, ctx.theme.border().hairline)),
                corner_radius: [ctx.chrome_radii.sm; 4],
                ..crate::WidgetQuad::default()
            }),
        );
        if self.indeterminate {
            let dash_height = (extent / 8.0).max(1.5);
            let dash_inset = extent / 4.0;
            out.push(
                4,
                crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                    rect: crate::LayoutBox {
                        x: indicator.x + dash_inset,
                        y: indicator.y + (extent - dash_height) / 2.0,
                        width: (extent - dash_inset * 2.0).max(0.0),
                        height: dash_height,
                    },
                    fill: Some(fg.into()),
                    corner_radius: [dash_height / 2.0; 4],
                    ..crate::WidgetQuad::default()
                }),
            );
        } else if self.checked {
            out.push(
                4,
                crate::WidgetPaintOp::Text(crate::WidgetText {
                    bounds: indicator,
                    content: crate::TextValue::from("✓"),
                    color: Some(fg.into()),
                    font_size: extent * 0.75,
                    font_weight: Some(ctx.theme.typography().bold),
                    horizontal_alignment: crate::TextHorizontalAlignment::Center,
                    vertical_alignment: crate::TextVerticalAlignment::Center,
                    ellipsis: false,
                    wrap: false,
                    max_lines: None,
                    italic: None,
                    underline: None,
                    line_through: None,
                    spans: crate::WidgetTextSpans::None,
                    preserve_lines: None,
                    inherit: crate::WidgetTextInherit::None,
                    line_height: None,
                    tabular_nums: false,
                    ..Default::default()
                }),
            );
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    pub label: String,
    pub hint: Option<Arc<str>>,
    /// Spoken name in place of the visible one (`aria-label`): for a control
    /// drawn without text, or several sharing one visible word. `None` keeps
    /// the visible label.
    pub accessible_name: Option<Arc<str>>,
    /// Said after the name by assistive technology (`aria-description`),
    /// never drawn. `None` says nothing more.
    pub accessible_description: Option<Arc<str>>,
    pub checked: bool,
    pub control_position: nana_ui_core::SwitchControlPosition,
    pub size: nana_ui_core::ControlSize,
    pub disabled: bool,
    pub loading: bool,
    pub(crate) loading_phase: f32,
    pub invalid: bool,
    pub style: NodeStyle,
}

impl Switch {
    pub fn new(label: impl Into<String>, checked: bool) -> Self {
        Self {
            label: label.into(),
            hint: None,
            accessible_name: None,
            accessible_description: None,
            checked,
            control_position: nana_ui_core::SwitchControlPosition::End,
            size: nana_ui_core::ControlSize::Medium,
            disabled: false,
            loading: false,
            loading_phase: 0.0,
            invalid: false,
            style: switch_style(),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        self.hint = Some(hint.into());
        self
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
    pub fn control_position(mut self, position: nana_ui_core::SwitchControlPosition) -> Self {
        self.control_position = position;
        self
    }
    pub fn size(mut self, size: nana_ui_core::ControlSize) -> Self {
        self.size = size;
        self.style
            .set_control_height(Some(nana_ui_core::ControlHeight::Min(size)));
        self.style.set_control_padding_x(Some(size.into()));
        Arc::make_mut(&mut self.style.layout)
            .theme
            .control_typography(size);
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

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }
}

impl ComponentView for Switch {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::SWITCH.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        loading: Some(|switch| {
            switch
                .loading
                .then_some(crate::framework::LoadingComponent::Switch)
        }),
        activation: Some(crate::AppContext::toggle_switch),
        animation_sample: Some(|cx, target, sample, _| {
            cx.update_component(Entity::<Self>::from_stable_id(target), |switch, _| {
                switch.loading_phase = sample.progress;
            })
            .is_ok()
        }),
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
            tag: "switch".into(),
        }
    }

    /// A bare switch's width is spent from the installed metrics in
    /// `project`, which no layout intent re-resolves.
    fn wants_metrics_reproject() -> bool {
        true
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.text(id).is_some_and(|text| !text.is_empty()) {
            mutations.set_text(
                id,
                TextContent {
                    value: String::new().into(),
                },
            );
        }
        let thumb_progress = match world.widget_visual_as::<SwitchVisual>(id) {
            Some(visual)
                if visual.checked != self.checked
                    || crate::component_animation_id(
                        crate::component_animation_kinds::SWITCH,
                        id,
                    )
                    .is_some_and(|animation| world.animation_is_active(animation)) =>
            {
                visual.thumb_progress
            }
            _ => f32::from(self.checked),
        };
        let visual = SwitchVisual {
            thumb_progress,
            label: Arc::from(self.label.as_str()),
            hint: self.hint.clone(),
            checked: self.checked,
            control_position: self.control_position,
            size: self.size,
            loading: self.loading,
            loading_phase: self.loading_phase,
            invalid: self.invalid,
        };
        if world.widget_visual_as::<SwitchVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        // A switch with nothing to say beside it — a row's trailing toggle —
        // is its track. There is no text to give the node a width, so `Fill`
        // would stretch an invisible hit box across the row, and nothing to
        // inset, so the control padding would only eat the track.
        let bare = self.label.is_empty() && self.hint.is_none();
        let metrics = world.theme_metrics();
        let mut effective_style = self.style.clone();
        {
            let layout = Arc::make_mut(&mut effective_style.layout);
            if layout.width.is_none() {
                layout.width = Some(if bare {
                    nana_ui_core::LengthSpec::Px(metrics.switch.track_width)
                } else {
                    nana_ui_core::LengthSpec::Fill
                });
            }
        }
        // The track and the label over hint column are content parts (#205):
        // intrinsic measure gives the box their height, so the style only
        // holds the size step's floor. A CSS box is a spent number; don't let
        // intent write the control height back over it.
        if effective_style.layout.height.is_some() || effective_style.layout.theme.height.is_some()
        {
            effective_style.set_control_height(None);
        } else if effective_style.control_height_step().is_none() {
            effective_style.set_control_height(Some(nana_ui_core::ControlHeight::Min(self.size)));
        }
        // Only when the caller spent no inset of its own, the way the control
        // height right above is guarded.
        //
        // Writing it unconditionally made `control_padding_x` the one intent
        // field a switch could not opt out of. It overwrites `padding_left` /
        // `padding_right`, so a switch with no label — which has no text to
        // supply its width — was left a content box `width - 2 * inset` wide,
        // and the track clamps to `min(track_width, content width)`: at the
        // default inset, a 2pt sliver with a thumb beside it. Clearing
        // `control_padding_x` was no escape either, because it starts `None`
        // and this line put it straight back.
        //
        // Authored padding is the signal, not an unset intent field: a caller
        // that spent a number on this edge said what it wanted there, and a
        // component default must not overwrite it — the same rule
        // `Button::layout` states for a caller that hands over a whole box.
        let authored_inset = effective_style.layout.padding.is_some()
            || effective_style.layout.padding_left.is_some()
            || effective_style.layout.padding_right.is_some();
        if effective_style.control_padding_x_step().is_none() && !authored_inset && !bare {
            effective_style.set_control_padding_x(Some(self.size.into()));
        }
        if self.invalid {
            effective_style.set_border(Some(nana_ui_core::SemanticColorRole::Danger));
        }
        // A bare switch is its track, and the track already answers hover and
        // press (geometry tints its fill and border). The box wash a labelled
        // switch spreads under its text would here be a rounded square past
        // the pill's ends, wider than the control the pointer is on.
        if bare {
            effective_style.interaction.hovered.background = None;
            effective_style.interaction.pressed.background = None;
        }
        effective_style.interaction.disabled.foreground =
            Some(nana_ui_core::SemanticColorRole::Muted);
        project_common(
            id,
            world,
            mutations,
            &effective_style,
            InteractionState {
                pointer_events: !self.disabled && !self.loading,
                focusable: !self.disabled && !self.loading,
            },
            AccessibilityState {
                role: AccessibilityRole::Switch,
                label: Some(
                    self.accessible_name
                        .clone()
                        .unwrap_or_else(|| Arc::from(self.label.as_str())),
                ),
                description: self.accessible_description.clone(),
                disabled: self.disabled,
                checked: Some(self.checked),
                busy: self.loading,
                invalid: self.invalid,
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual state for [`Switch`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct SwitchVisual {
    pub thumb_progress: f32,
    pub label: Arc<str>,
    pub hint: Option<Arc<str>>,
    pub checked: bool,
    pub control_position: nana_ui_core::SwitchControlPosition,
    pub size: nana_ui_core::ControlSize,
    pub loading: bool,
    pub loading_phase: f32,
    pub invalid: bool,
}

/// A checkbox's row: its `indicator` square, then its label, which takes
/// the rest of the row so the label's own alignment has the room the old
/// hand-placed label box gave it. The gap stands only before a label.
fn checkbox_parts(
    indicator: f32,
    gap: f32,
    labelled: bool,
    text: crate::layout_engine::Size,
) -> [Option<crate::layout_engine::parts::FlexPart>; 3] {
    use crate::LayoutPartKind;
    use crate::layout_engine::parts::FlexPart;
    let mut mark = FlexPart::new(
        LayoutPartKind::Indicator,
        crate::layout_engine::Size::new(indicator, indicator),
    );
    mark.gap_after = if labelled { gap } else { 0.0 };
    let mut label = FlexPart::new(LayoutPartKind::TextContent, text);
    label.grow = 1.0;
    label.shrink = 1.0;
    label.align = nana_ui_core::AlignSpec::Stretch;
    [Some(mark), Some(label), None]
}

/// A switch's content before placement: its track and, beside it, a column
/// of its label over its hint. Intrinsic measure ([`Self::extent`]) and
/// placement ([`switch_parts`]) both read this one declaration.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct SwitchInputs {
    pub track: crate::layout_engine::Size,
    /// Between the track and the text column, when there is one.
    pub gap: f32,
    /// The track ends the row (`SwitchControlPosition::End`).
    pub end: bool,
    /// The row runs right to left (`direction: rtl`), so its start, and the
    /// track's "on" end, are on the right (#388).
    pub reverse: bool,
    /// The switch says something beside its track: a label or a hint.
    pub labelled: bool,
    /// The text column's natural width: the wider of the label's and the
    /// hint's single lines.
    pub text: f32,
    pub label_line: f32,
    /// The gap above the hint and the hint's line, when it has one.
    pub hint: Option<(f32, f32)>,
}

impl SwitchInputs {
    fn column_height(&self) -> f32 {
        if !self.labelled {
            return 0.0;
        }
        self.label_line + self.hint.map_or(0.0, |(gap, line)| gap + line)
    }

    /// What the switch holds beside its text: the track and its gap, and the
    /// taller of the track and the text column.
    pub fn extent(&self) -> crate::layout_engine::Size {
        crate::layout_engine::Size::new(
            self.track.width.max(0.0)
                + if self.labelled {
                    self.gap.max(0.0)
                } else {
                    0.0
                },
            self.track.height.max(0.0).max(self.column_height()),
        )
    }
}

/// A switch's track, label and hint in `bounds`. The row is the track and a
/// text column that takes the rest; a track at the end is the same row
/// reversed, so it keeps the end edge when the box is too narrow for both.
/// A right-to-left switch mirrors the row. The column stacks the label line
/// over the hint, or is all label.
fn switch_parts(
    bounds: crate::LayoutBox,
    inputs: SwitchInputs,
) -> crate::layout_engine::parts::ContentParts {
    use crate::LayoutPartKind;
    use crate::layout_engine::parts::{FlexPart, content_parts, flex_parts};
    use nana_ui_core::{AlignSpec, FlexDirection, JustifySpec};
    let mut track = FlexPart::new(
        if inputs.end {
            LayoutPartKind::TrailingContent
        } else {
            LayoutPartKind::LeadingContent
        },
        inputs.track,
    );
    track.gap_after = if inputs.labelled { inputs.gap } else { 0.0 };
    let column = inputs.labelled.then(|| {
        let mut part = FlexPart::new(
            LayoutPartKind::Label,
            crate::layout_engine::Size::new(0.0, inputs.column_height()),
        );
        part.grow = 1.0;
        part.shrink = 1.0;
        part.align = AlignSpec::Stretch;
        part
    });
    let [track, column] = flex_parts(
        bounds,
        FlexDirection::Row,
        JustifySpec::Start,
        inputs.end != inputs.reverse,
        [Some(track), column],
    );
    let Some(column) = column else {
        return content_parts([track]);
    };
    let Some((gap, line)) = inputs.hint else {
        return content_parts([track, Some(column)]);
    };
    let mut label = FlexPart::new(
        LayoutPartKind::Label,
        crate::layout_engine::Size::new(0.0, inputs.label_line),
    );
    label.align = AlignSpec::Stretch;
    label.gap_after = gap;
    let mut hint = FlexPart::new(
        LayoutPartKind::Hint,
        crate::layout_engine::Size::new(0.0, line),
    );
    hint.align = AlignSpec::Stretch;
    let [label, hint] = flex_parts(
        column.bounds,
        FlexDirection::Column,
        JustifySpec::Start,
        false,
        [Some(label), Some(hint)],
    );
    content_parts([track, label, hint])
}

impl SwitchVisual {
    pub(crate) fn inputs(&self, id: StableNodeId, world: &UiWorld) -> SwitchInputs {
        let node_theme = world.node_theme(id);
        let track = node_theme.metrics().switch;
        let typography = node_theme.typography();
        let line = |font: f32| (font * typography.line / typography.body).max(font);
        let measure = world.chrome_text_measure(id);
        let label_width = if self.label.is_empty() {
            0.0
        } else {
            measure.width(
                &self.label,
                self.size.text_size_in(typography),
                Some(typography.medium),
            )
        };
        let hint_width = self.hint.as_ref().map_or(0.0, |hint| {
            measure.width(
                hint,
                self.size.caption_size_in(typography),
                Some(typography.regular),
            )
        });
        SwitchInputs {
            track: crate::layout_engine::Size::new(track.track_width, track.track_height),
            gap: track.label_gap,
            end: self.control_position == nana_ui_core::SwitchControlPosition::End,
            reverse: world.right_to_left(id),
            labelled: !self.label.is_empty() || self.hint.is_some(),
            text: label_width.max(hint_width),
            label_line: line(self.size.text_size_in(typography)),
            hint: self.hint.as_ref().map(|_| {
                (
                    node_theme.spacing().xxs,
                    line(self.size.caption_size_in(typography)),
                )
            }),
        }
    }
}

#[cfg(test)]
impl SwitchVisual {
    pub(crate) fn in_world(world: &UiWorld, id: StableNodeId) -> Option<&Self> {
        world.widget_visual_as::<Self>(id)
    }
}

impl crate::WidgetVisual for SwitchVisual {
    fn replaced_by(
        &self,
        world: &mut crate::UiWorld,
        id: crate::StableNodeId,
        next: Option<&crate::WidgetVisualHandle>,
    ) -> crate::VisualReplace {
        // A flipped switch slides its thumb from where it is drawn now.
        if let Some(next) = next.and_then(|next| next.downcast_ref::<Self>())
            && self.checked != next.checked
        {
            let theme = world.node_theme(id);
            let duration = theme.duration(nana_ui_core::MotionRole::OverlayFade);
            let easing = theme.motion().easing(nana_ui_core::EasingRole::Standard);
            world.start_component_track(
                id,
                crate::component_animation_kinds::SWITCH,
                duration,
                easing,
                crate::AnimatableProperty::Progress,
                crate::MotionValue::Scalar(self.thumb_progress),
                crate::MotionValue::Scalar(f32::from(next.checked)),
                crate::MotionInterrupt::Retarget,
                None,
            );
        }
        crate::VisualReplace::NONE
    }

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
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_FAMILY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_SWITCH)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn apply_animation_sample(
        &self,
        kind: u64,
        sample: &crate::AnimationSample,
    ) -> Option<crate::WidgetVisualHandle> {
        if kind != crate::component_animation_kinds::SWITCH {
            return None;
        }
        let mut next = self.clone();
        next.thumb_progress = match sample.value {
            crate::MotionValue::Scalar(value) => value.clamp(0.0, 1.0),
            _ => sample.progress,
        };
        Some(crate::WidgetVisualHandle::new(next))
    }

    fn is_document_select_target(&self) -> bool {
        true
    }

    fn content_layout_changed(&self, prev: Option<&dyn std::any::Any>) -> bool {
        prev.and_then(|p| p.downcast_ref::<Self>()).is_none_or(|a| {
            (&a.label, &a.hint, a.control_position, a.size)
                != (&self.label, &self.hint, self.control_position, self.size)
        })
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn advance_loading_phase(&self, phase: f32) -> Option<crate::WidgetVisualHandle> {
        Some(crate::WidgetVisualHandle::new(Self {
            loading_phase: phase,
            ..self.clone()
        }))
    }

    fn intrinsic_chrome_content(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> crate::WidgetVisualContent {
        let inputs = self.inputs(id, world);
        let extent = inputs.extent();
        crate::WidgetVisualContent {
            width: extent.width,
            height: extent.height,
            text: if inputs.labelled { inputs.text } else { 0.0 },
        }
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: crate::LayoutBox,
        content: crate::LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(switch_parts(content, self.inputs(id, world)))
    }

    fn paint(&self, ctx: &crate::WidgetPaintCtx<'_>) -> crate::WidgetPaintOutput {
        use crate::LayoutPartKind;
        let control = ctx
            .content_part(
                if self.control_position == nana_ui_core::SwitchControlPosition::End {
                    LayoutPartKind::TrailingContent
                } else {
                    LayoutPartKind::LeadingContent
                },
            )
            .unwrap_or(crate::LayoutBox {
                width: 0.0,
                height: 0.0,
                ..ctx.content
            });
        let label_bounds = ctx
            .content_part(LayoutPartKind::Label)
            .unwrap_or(crate::LayoutBox {
                width: 0.0,
                ..ctx.content
            });
        let hint_bounds = ctx.content_part(LayoutPartKind::Hint);
        let palette = ctx.style_model;
        let (hovered, pressed, disabled) = ctx.world.widget_interaction_state(ctx.id);
        let recipe = ctx.theme.recipes().switch();
        let chrome = if self.checked { recipe.on } else { recipe.off };
        let (track, edge, thumb) = if pressed {
            (
                chrome.pressed_track,
                chrome.pressed_border,
                chrome.pressed_thumb,
            )
        } else if hovered {
            (chrome.hover_track, chrome.hover_border, chrome.hover_thumb)
        } else {
            (chrome.track, chrome.border, chrome.thumb)
        };
        let edge = if self.invalid {
            Some(SemanticColorMix::role(SemanticColorRole::Danger))
        } else if edge.is_none() && ctx.world.high_contrast() {
            Some(SemanticColorMix::role(SemanticColorRole::Border))
        } else {
            edge
        };
        let paint = |mix: SemanticColorMix| {
            let mut color = mix.resolve(palette).as_rgba_array();
            if disabled {
                color[3] *= recipe.disabled_opacity;
            }
            color
        };
        let track_background = paint(track);
        let track_border = edge.map(paint);
        let thumb_background = paint(thumb);
        let border_width = ctx.theme.border().hairline;
        let inset = control.height * (3.0 / 16.0);
        let thumb_extent =
            (control.height * (10.0 / 16.0)).min((control.width - 2.0 * inset).max(0.0));
        let thumb_width =
            (thumb_extent * recipe.thumb_aspect).min((control.width - 2.0 * inset).max(0.0));
        let travel = (control.width - 2.0 * inset - thumb_width).max(0.0);
        let rtl = ctx.style.direction == nana_ui_core::DirSpec::Rtl;
        let progress = self.thumb_progress.clamp(0.0, 1.0);
        let progress = if rtl { 1.0 - progress } else { progress };
        let thumb = crate::LayoutBox {
            x: control.x + inset + travel * progress,
            y: control.y + (control.height - thumb_extent) / 2.0,
            width: thumb_width,
            height: thumb_extent,
        };
        let label_color = ctx.text_paint();
        let mut out = crate::WidgetPaintOutput {
            root_surface: Some(crate::WidgetRootSurface {
                border_color: Some(None),
                border_width: Some(0.0),
                ..Default::default()
            }),
            ..crate::WidgetPaintOutput::new()
        };
        out.push(
            2,
            crate::WidgetPaintOp::Text(crate::WidgetText {
                bounds: label_bounds,
                content: crate::TextValue::from(Arc::clone(&self.label)),
                color: Some(label_color),
                font_size: self.size.text_size_in(ctx.theme.typography()),
                font_weight: Some(ctx.theme.typography().medium),
                horizontal_alignment: crate::TextHorizontalAlignment::Start,
                vertical_alignment: crate::TextVerticalAlignment::Center,
                ellipsis: true,
                wrap: false,
                max_lines: None,
                italic: None,
                underline: None,
                line_through: None,
                preserve_lines: None,
                line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(
                    label_bounds.height,
                ))),
                tabular_nums: false,
                ..Default::default()
            }),
        );
        if let Some((hint, hint_bounds)) = self.hint.as_ref().zip(hint_bounds) {
            let hint_color = ctx.secondary_text_paint();
            out.push(
                3,
                crate::WidgetPaintOp::Text(crate::WidgetText {
                    bounds: hint_bounds,
                    content: crate::TextValue::from(Arc::clone(hint)),
                    color: Some(hint_color),
                    font_size: self.size.caption_size_in(ctx.theme.typography()),
                    font_weight: Some(ctx.theme.typography().regular),
                    horizontal_alignment: crate::TextHorizontalAlignment::Start,
                    vertical_alignment: crate::TextVerticalAlignment::Center,
                    ellipsis: true,
                    wrap: false,
                    max_lines: None,
                    italic: None,
                    underline: None,
                    line_through: None,
                    preserve_lines: None,
                    line_height: Some(Some(nana_ui_core::LineHeightSpec::Absolute(
                        hint_bounds.height,
                    ))),
                    tabular_nums: false,
                    ..Default::default()
                }),
            );
        }
        out.push(
            4,
            crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                rect: control,
                fill: Some(track_background.into()),
                border: track_border.map(|color| (color.into(), border_width)),
                corner_radius: [control.height / 2.0; 4],
                ..crate::WidgetQuad::default()
            }),
        );
        out.push(
            5,
            crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                rect: thumb,
                fill: Some(thumb_background.into()),
                corner_radius: [thumb_extent.min(thumb_width) / 2.0; 4],
                ..crate::WidgetQuad::default()
            }),
        );
        if self.loading {
            let spinner_fg = palette
                .color(
                    ctx.theme
                        .recipes()
                        .foreground(nana_ui_core::ComponentRecipeId::Switch, self.checked),
                )
                .as_rgba_array();
            out.push(
                6,
                crate::WidgetPaintOp::Icon(crate::WidgetIcon {
                    bounds: crate::LayoutBox {
                        x: if rtl {
                            control.x + control.width - control.height * 15.0 / 16.0
                        } else {
                            control.x + control.height / 16.0
                        },
                        y: control.y + control.height / 16.0,
                        width: control.height * 14.0 / 16.0,
                        height: control.height * 14.0 / 16.0,
                    },
                    glyph: crate::WidgetGlyph::Spinner {
                        phase: (self.loading_phase.clamp(0.0, 1.0) * 8.0).floor() as u8 % 8,
                    },
                    color: Some(spinner_fg.into()),
                    align_to_adjacent_text: false,
                }),
            );
        }
        if ctx.is_focus_visible() {
            out.push(
                7,
                crate::WidgetPaintOp::Quad(crate::WidgetQuad {
                    rect: crate::LayoutBox {
                        x: control.x - 4.0 * border_width,
                        y: control.y - 4.0 * border_width,
                        width: control.width + 8.0 * border_width,
                        height: control.height + 8.0 * border_width,
                    },
                    fill: None,
                    border: ctx.border_paint().map(|color| (color, 2.0 * border_width)),
                    corner_radius: [control.height / 2.0 + 4.0 * border_width; 4],
                    ..crate::WidgetQuad::default()
                }),
            );
        }
        out
    }
}

#[cfg(test)]
pub(crate) fn switch_thumb_progress(world: &UiWorld, id: StableNodeId) -> f32 {
    world
        .widget_visual_as::<SwitchVisual>(id)
        .unwrap()
        .thumb_progress
}

#[cfg(test)]
mod switch_recipe_tests {
    use super::*;
    use crate::{DocumentId, LayoutViewport, Switch};
    use nana_ui_core::{SwitchPaint, SwitchRecipe, ThemeDefinition};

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
    fn the_switch_recipe_drives_track_edge_and_thumb() {
        let document = DocumentId::new(1).unwrap();
        let mut context = AppContext::new();
        let switch = context
            .create_component(document, Switch::new("Auto", false))
            .unwrap();
        let id = switch.stable_id();
        let layout = |context: &mut AppContext| {
            context
                .layout_document(document, LayoutViewport::new(200.0, 60.0))
                .unwrap();
        };
        layout(&mut context);
        let quads = recipe_quads(&context, id);
        assert!(quads[0].1.border.is_none());
        assert_eq!(quads[1].1.rect.width, quads[1].1.rect.height);

        let role = SemanticColorMix::role;
        let recipe = SwitchRecipe {
            off: SwitchPaint {
                track: role(SemanticColorRole::Hover),
                border: Some(role(SemanticColorRole::BorderStrong)),
                thumb: role(SemanticColorRole::Faint),
                hover_thumb: role(SemanticColorRole::Muted),
                pressed_thumb: role(SemanticColorRole::Text),
                ..SwitchRecipe::DEFAULT.off
            },
            thumb_aspect: 1.4,
            disabled_opacity: 0.45,
            ..SwitchRecipe::DEFAULT
        };
        context
            .set_theme_definition(&ThemeDefinition::NANA_LIGHT.with_switch(recipe))
            .unwrap();
        layout(&mut context);
        let palette = nana_ui_core::SemanticPalette::light();
        let fill = |quads: &[(u64, crate::WidgetQuad)], index: usize| {
            quads[index]
                .1
                .fill
                .map(nana_ui_core::PaintColor::to_srgb)
                .unwrap()
        };
        let quads = recipe_quads(&context, id);
        assert!(quads[0].1.border.is_some());
        assert_eq!(fill(&quads, 0), palette.hover.as_rgba_array());
        assert_eq!(fill(&quads, 1), palette.faint.as_rgba_array());
        let thumb = quads[1].1.rect;
        assert!((thumb.width / thumb.height - 1.4).abs() < 0.001);

        context.set_pointer_hover(document, 1, Some(id)).unwrap();
        assert_eq!(
            fill(&recipe_quads(&context, id), 1),
            palette.muted.as_rgba_array()
        );
        context.press_pointer(document, 1, id).unwrap();
        assert_eq!(
            fill(&recipe_quads(&context, id), 1),
            palette.text.as_rgba_array()
        );
        context.release_pointer(document, 1).unwrap();
        context.set_pointer_hover(document, 1, None).unwrap();

        context
            .update_component(switch, |switch, _| switch.disabled = true)
            .unwrap();
        let quads = recipe_quads(&context, id);
        assert!((fill(&quads, 1)[3] - palette.faint.a * 0.45).abs() < 0.001);

        // Without a fill to tell them apart, system high contrast outlines it.
        context.set_high_contrast(true);
        assert!(recipe_quads(&context, id)[0].1.border.is_some());
    }
}
