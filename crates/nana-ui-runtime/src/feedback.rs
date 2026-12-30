use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

#[cfg(test)]
use crate::Icons;
use crate::widget_visual::widget_text_region;
use crate::{
    AccessibilityRole, AccessibilityState, AlignSpec, AnimationDirection, AnimationFillMode,
    AnimationIteration, AnimationPlayState, AnimationPlayback, AnimationSpec, ComponentTextRegion,
    ComponentView, ComputedStyle, Easing, Entity, FlexDirection, InteractionState, JustifySpec,
    LayoutBox, LayoutPartKind, LengthSpec, MutationQueue, NodeKind, NodeStyle, SemanticColorRole,
    StableNodeId, TextContent, TextHorizontalAlignment, TextValue, TextVerticalAlignment, UiWorld,
    WidgetIcon, WidgetPaintCtx, WidgetPaintOp, WidgetPaintOutput, WidgetQuad, WidgetRootSurface,
    WidgetTaggedOp, WidgetVisual, WidgetVisualContent, component_animation_id,
    component_animation_kinds,
};
use nana_ui_core::{ComponentRecipeId, Icon, SemanticColorMix};

const STATUS_DOT_FRACTION: f32 = 10.0 / 24.0;
const PROGRESS_SWEEP_SEGMENT: f32 = 0.35;

fn status_dot_lane(compact: bool, id: StableNodeId, world: &UiWorld, badge: bool) -> (f32, f32) {
    let spacing = world.node_theme(id).spacing();
    match (badge, compact) {
        (true, true) => (spacing.sm, spacing.xs),
        (true, false) => (spacing.md, spacing.sm),
        (false, true) => (spacing.xl, spacing.xs),
        (false, false) => (spacing.xxl, spacing.sm),
    }
}

/// A status dot's row: the dot centred in its `slot`, then the label, which
/// takes the rest of the row. The space either side of the dot is a spacer
/// before it and part of its gap after it, so the published
/// `LeadingContent` is the dot itself.
fn status_dot_parts(
    slot: f32,
    diameter: f32,
    gap: f32,
    text: crate::layout_engine::Size,
) -> [Option<crate::layout_engine::parts::FlexPart>; 3] {
    use crate::LayoutPartKind;
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::FlexPart;
    let inset = ((slot - diameter) / 2.0).max(0.0);
    let lead = FlexPart::new(LayoutPartKind::ComponentContent, Size::new(inset, 0.0));
    let mut dot = FlexPart::new(
        LayoutPartKind::LeadingContent,
        Size::new(diameter, diameter),
    );
    dot.gap_after = inset + gap;
    let mut label = FlexPart::new(LayoutPartKind::TextContent, text);
    label.grow = 1.0;
    label.shrink = 1.0;
    label.align = AlignSpec::Stretch;
    [Some(lead), Some(dot), Some(label)]
}

fn status_dot_flex_parts(
    slot: f32,
    gap: f32,
    text: crate::layout_engine::Size,
) -> [Option<crate::layout_engine::parts::FlexPart>; 3] {
    status_dot_parts(slot, slot * STATUS_DOT_FRACTION, gap, text)
}

/// An empty state's text block before placement: an optional icon over its
/// title over an optional message, the parts it lays out before its action
/// (#385).
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct EmptyStateInputs {
    pub icon: Option<f32>,
    pub gap: f32,
    pub centred: bool,
    pub action: Option<f32>,
}

impl EmptyStateInputs {
    fn column(
        &self,
        title: crate::layout_engine::Size,
        message: Option<crate::layout_engine::Size>,
    ) -> [Option<crate::layout_engine::parts::FlexPart>; 3] {
        use crate::LayoutPartKind;
        use crate::layout_engine::Size;
        use crate::layout_engine::parts::FlexPart;
        let item = |kind, size: Size, gap_after| {
            let mut part = FlexPart::new(kind, size);
            part.align = if self.centred {
                AlignSpec::Center
            } else {
                AlignSpec::Start
            };
            part.gap_after = gap_after;
            part
        };
        [
            self.icon.map(|icon| {
                item(
                    LayoutPartKind::LeadingContent,
                    Size::new(icon, icon),
                    self.gap,
                )
            }),
            Some(item(
                LayoutPartKind::Header,
                title,
                if message.is_some() { self.gap } else { 0.0 },
            )),
            message.map(|message| item(LayoutPartKind::Detail, message, 0.0)),
        ]
    }

    pub fn block_height(
        &self,
        title: crate::layout_engine::Size,
        message: Option<crate::layout_engine::Size>,
    ) -> f32 {
        let mut height = title.height;
        if let Some(icon) = self.icon {
            height += icon + self.gap;
        }
        if let Some(message) = message {
            height += self.gap + message.height;
        }
        if let Some(lead) = self.action {
            height += self.gap + lead;
        }
        height
    }
}

fn empty_state_parts(
    content: LayoutBox,
    inputs: EmptyStateInputs,
    title: crate::layout_engine::Size,
    message: Option<crate::layout_engine::Size>,
) -> crate::layout_engine::parts::ContentParts {
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::{content_parts, flex_parts};
    let band = content;
    let fit = |size: Size| Size::new(size.width.clamp(0.0, band.width), size.height);
    let column = inputs.column(fit(title), message.map(fit));
    let height = column
        .iter()
        .flatten()
        .map(|part| part.preferred.height.max(0.0) + part.gap_after.max(0.0))
        .sum::<f32>();
    content_parts(flex_parts(
        LayoutBox {
            height: height + 1.0,
            ..band
        },
        FlexDirection::Column,
        JustifySpec::Start,
        false,
        column,
    ))
}

fn paired_text_parts(
    bounds: LayoutBox,
    label: crate::layout_engine::Size,
    value: crate::layout_engine::Size,
    gap: f32,
    min_value_width: f32,
    reverse: bool,
) -> crate::layout_engine::parts::ContentParts {
    use crate::LayoutPartKind;
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::{
        FlexPart, content_parts, flex_parts, priority_secondary_width,
    };
    let value_width =
        priority_secondary_width(bounds.width, label.width, value.width, gap, min_value_width);
    let label_width = label.width.min((bounds.width - value_width - gap).max(0.0));
    let mut spacer = FlexPart::new(LayoutPartKind::ComponentContent, Size::default());
    spacer.grow = 1.0;
    spacer.gap_after = gap.min((bounds.width - value_width - label_width).max(0.0));
    let solved = flex_parts(
        bounds,
        FlexDirection::Row,
        JustifySpec::Start,
        reverse,
        [
            Some(FlexPart::new(
                LayoutPartKind::Label,
                Size::new(label_width, label.height),
            )),
            Some(spacer),
            Some(FlexPart::new(
                LayoutPartKind::Value,
                Size::new(value_width, value.height),
            )),
        ],
    );
    content_parts([solved[0], solved[2]])
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ProgressInputs {
    pub label: Option<f32>,
    pub cancel: Option<f32>,
    pub cancel_gap: f32,
    pub gap: f32,
    pub thickness: f32,
}

impl ProgressInputs {
    fn heading(&self) -> f32 {
        self.label
            .unwrap_or(0.0)
            .max(self.cancel.unwrap_or(0.0))
            .max(0.0)
    }

    pub fn extent(&self) -> f32 {
        let heading = self.heading();
        if heading > 0.0 {
            heading + self.gap.max(0.0) + self.thickness.max(0.0)
        } else {
            self.thickness.max(0.0)
        }
    }
}

fn progress_parts(
    content: LayoutBox,
    inputs: ProgressInputs,
) -> crate::layout_engine::parts::ContentParts {
    use crate::LayoutPartKind;
    use crate::layout_engine::Size;
    use crate::layout_engine::parts::{FlexPart, NO_CONTENT_PARTS, content_parts, flex_parts};
    let heading = inputs.heading();
    if heading <= 0.0 {
        return NO_CONTENT_PARTS;
    }
    let row = LayoutBox {
        height: heading.min(content.height),
        ..content
    };
    let label = inputs.label.map(|line| {
        let mut part = FlexPart::new(LayoutPartKind::Label, Size::new(0.0, line));
        part.grow = 1.0;
        part.shrink = 1.0;
        part.gap_after = if inputs.cancel.is_some() {
            inputs.cancel_gap
        } else {
            0.0
        };
        part
    });
    let cancel = inputs
        .cancel
        .map(|cancel| FlexPart::new(LayoutPartKind::TrailingContent, Size::new(cancel, cancel)));
    let [label, cancel] = flex_parts(
        row,
        FlexDirection::Row,
        JustifySpec::End,
        false,
        [label, cancel],
    );
    content_parts([label, cancel])
}

fn progress_track(content: LayoutBox, inputs: ProgressInputs) -> LayoutBox {
    let thickness = inputs.thickness.max(0.0);
    let heading = inputs.heading();
    if heading > 0.0 {
        let y = content.y + heading + inputs.gap.max(0.0);
        LayoutBox {
            y,
            height: thickness.min((content.y + content.height - y).max(0.0)),
            ..content
        }
    } else {
        LayoutBox {
            y: content.y + (content.height - thickness).max(0.0) / 2.0,
            height: thickness.min(content.height),
            ..content
        }
    }
}

fn status_dot_intrinsic(
    compact: bool,
    id: StableNodeId,
    world: &UiWorld,
    badge: bool,
) -> WidgetVisualContent {
    let (slot, gap) = status_dot_lane(compact, id, world, badge);
    let parts = status_dot_flex_parts(slot, gap, crate::layout_engine::Size::default());
    let chrome = crate::layout_engine::parts::chrome_extent(&parts);
    WidgetVisualContent {
        width: chrome.width,
        height: chrome.height,
        text: 0.0,
    }
}

fn status_dot_content_parts(
    compact: bool,
    badge: bool,
    id: StableNodeId,
    world: &UiWorld,
    content: LayoutBox,
) -> crate::layout_engine::parts::ContentParts {
    let (slot, gap) = status_dot_lane(compact, id, world, badge);
    let text = world.text_metrics(id).unwrap_or_default();
    let parts = status_dot_flex_parts(
        slot,
        gap,
        crate::layout_engine::Size::new(text.width, text.height),
    );
    // The spacer before the dot is not a part of its own.
    let [_, dot, label, ..] =
        crate::layout_engine::parts::start_row_parts(content, parts, world.right_to_left(id));
    crate::layout_engine::parts::content_parts([dot, label])
}

fn status_dot_max_width(
    compact: bool,
    badge: bool,
    id: StableNodeId,
    world: &UiWorld,
    available_width: f32,
    available_height: f32,
) -> f32 {
    let (slot, gap) = status_dot_lane(compact, id, world, badge);
    let parts = status_dot_flex_parts(slot, gap, crate::layout_engine::Size::default());
    crate::layout_engine::parts::text_budget(
        parts,
        crate::layout_engine::Size::new(available_width, available_height),
    )
}

#[allow(clippy::too_many_arguments)]
fn project_widget_visual<V: WidgetVisual + PartialEq + Clone>(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    text: &str,
    style: NodeStyle,
    visual: V,
    pointer_events: bool,
    accessibility: AccessibilityState,
) {
    if world.text(id) != Some(text) {
        mutations.set_text(
            id,
            TextContent {
                value: text.to_owned().into(),
            },
        );
    }
    if world.node_style(id) != Some(&style) {
        mutations.set_style(id, style);
    }
    if world.widget_visual_as::<V>(id) != Some(&visual) {
        mutations.set_widget_visual(id, Some(visual));
    }
    let interaction = InteractionState {
        pointer_events,
        focusable: false,
    };
    if world.interaction(id) != Some(interaction) {
        mutations.set_interaction(id, interaction);
    }
    project_accessibility(id, world, mutations, accessibility);
}

fn project_accessibility(
    id: StableNodeId,
    world: &UiWorld,
    mutations: &mut MutationQueue,
    accessibility: AccessibilityState,
) {
    if !world.accessibility_eq(id, &accessibility) {
        mutations.set_accessibility(id, accessibility);
    }
}

fn status_foreground(tone: nana_ui_core::StatusTone) -> SemanticColorRole {
    crate::components::status_tone_role(tone)
}

fn status_background(tone: nana_ui_core::StatusTone) -> SemanticColorRole {
    match tone {
        nana_ui_core::StatusTone::Neutral => SemanticColorRole::Subtle,
        nana_ui_core::StatusTone::Info => SemanticColorRole::AccentSoft,
        nana_ui_core::StatusTone::Success => SemanticColorRole::Subtle,
        nana_ui_core::StatusTone::Warning => SemanticColorRole::WarningSoft,
        nana_ui_core::StatusTone::Danger => SemanticColorRole::Subtle,
    }
}

/// Compact semantic status text. It is descriptive and never owns an action.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBadge {
    pub label: Arc<str>,
    pub tone: nana_ui_core::StatusTone,
    pub compact: bool,
    pub style: NodeStyle,
}

impl StatusBadge {
    pub fn new(label: impl Into<Arc<str>>, tone: nana_ui_core::StatusTone) -> Self {
        Self {
            label: label.into(),
            tone,
            compact: true,
            style: NodeStyle::default(),
        }
    }

    pub fn tone(mut self, tone: nana_ui_core::StatusTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(status_foreground(self.tone)));
        style.set_background(Some(status_background(self.tone)));
        style.set_border(None);
        let layout = Arc::make_mut(&mut style.layout);
        // The dot and its gap are content parts (#205); the padding is the
        // pill's own inset on both sides.
        let (horizontal, vertical) = if self.compact {
            (nana_ui_core::space::SM, nana_ui_core::space::XXS)
        } else {
            (nana_ui_core::space::MD, nana_ui_core::space::XS)
        };
        layout.padding_left = Some(LengthSpec::Px(horizontal));
        layout.padding_right = Some(LengthSpec::Px(horizontal));
        use nana_ui_core::SpacingStep;
        let horizontal_step = if self.compact {
            SpacingStep::Sm
        } else {
            SpacingStep::Md
        };
        let vertical_step = if self.compact {
            SpacingStep::Xxs
        } else {
            SpacingStep::Xs
        };
        layout.theme.padding_left = Some(crate::theme_intent::space(horizontal_step));
        layout.theme.padding_right = Some(crate::theme_intent::space(horizontal_step));
        layout.theme.padding_top = Some(crate::theme_intent::space(vertical_step));
        layout.theme.padding_bottom = Some(crate::theme_intent::space(vertical_step));
        layout.padding_top = Some(LengthSpec::Px(vertical));
        layout.padding_bottom = Some(LengthSpec::Px(vertical));
        layout.border_width = Some(0.0);
        layout.border_radius = Some(nana_ui_core::FULL_RADIUS);
        layout.theme.border_radius =
            Some(nana_ui_core::ThemeToken::Radius(nana_ui_core::RadiusTier::Full).into());
        crate::theme_intent::font(
            layout,
            if self.compact {
                nana_ui_core::TypeRole::Hint
            } else {
                nana_ui_core::TypeRole::Meta
            },
        );
        crate::theme_intent::weight(layout, nana_ui_core::TextWeight::Medium);
        style
    }
}

impl ComponentView for StatusBadge {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::STATUS_BADGE.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "status-badge".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_widget_visual(
            id,
            world,
            mutations,
            self.label.as_ref(),
            self.effective_style(),
            StatusBadgeVisual {
                label: Arc::clone(&self.label),
                tone: self.tone,
                compact: self.compact,
            },
            false,
            AccessibilityState {
                role: AccessibilityRole::Text,
                label: Some(Arc::clone(&self.label)),
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual state for [`StatusBadge`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusBadgeVisual {
    pub label: Arc<str>,
    pub tone: nana_ui_core::StatusTone,
    pub compact: bool,
}

impl WidgetVisual for StatusBadgeVisual {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_STATUS)
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn intrinsic_chrome_content(&self, id: StableNodeId, world: &UiWorld) -> WidgetVisualContent {
        status_dot_intrinsic(self.compact, id, world, true)
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(status_dot_content_parts(
            self.compact,
            true,
            id,
            world,
            content,
        ))
    }

    fn node_text_max_width(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _layout: LayoutBox,
        available_width: f32,
        available_height: f32,
    ) -> Option<f32> {
        Some(status_dot_max_width(
            self.compact,
            true,
            id,
            world,
            available_width,
            available_height,
        ))
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let indicator = ctx
            .content_part(LayoutPartKind::LeadingContent)
            .unwrap_or(LayoutBox {
                width: 0.0,
                height: 0.0,
                ..ctx.content
            });
        let label_bounds =
            ctx.content_part(LayoutPartKind::TextContent)
                .map_or(ctx.content, |part| LayoutBox {
                    y: ctx.bounds.y,
                    height: ctx.bounds.height,
                    ..part
                });
        // The size layout measured the label at: the style's Hint or Meta
        // times the document's text scale. The theme's bare size would
        // overflow (and elide) a pill measured at a smaller system text size.
        let text_size = ctx.style.font_size;
        let foreground = ctx
            .style_model
            .color(ctx.theme.recipes().status().role(self.tone))
            .as_rgba_array();
        let mut background = foreground;
        background[3] *= 0.12;
        let mut out = WidgetPaintOutput {
            root_surface: Some(WidgetRootSurface {
                background: Some(Some(background.into())),
                border_color: Some(None),
                border_width: Some(0.0),
                ..WidgetRootSurface::default()
            }),
            ..WidgetPaintOutput::new()
        };
        out.push(
            2,
            WidgetPaintOp::Text(widget_text_region(
                &ComponentTextRegion {
                    bounds: label_bounds,
                    content: TextValue::from(Arc::clone(&self.label)),
                    color: Some(foreground.into()),
                    font_size: text_size,
                    font_weight: Some(ctx.theme.typography().medium),
                },
                TextHorizontalAlignment::Start,
                true,
            )),
        );
        out.push(
            3,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: indicator,
                fill: Some(foreground.into()),
                corner_radius: [999.0; 4],
                ..WidgetQuad::default()
            }),
        );
        out
    }
}

/// Standalone semantic status indicator dot without a text pill.
///
/// Defaults to [`SpacingStep::Sm`](nana_ui_core::SpacingStep::Sm) diameter and
/// uses the theme's status tone foreground role with [`RadiusTier::Full`](nana_ui_core::RadiusTier::Full).
#[derive(Debug, Clone, PartialEq)]
pub struct StatusDot {
    pub tone: nana_ui_core::StatusTone,
    pub size: Option<f32>,
    pub label: Option<Arc<str>>,
    pub style: NodeStyle,
}

impl StatusDot {
    pub fn new(tone: nana_ui_core::StatusTone) -> Self {
        Self {
            tone,
            size: None,
            label: None,
            style: NodeStyle::default(),
        }
    }

    pub fn tone(mut self, tone: nana_ui_core::StatusTone) -> Self {
        self.tone = tone;
        self
    }

    pub fn size(mut self, diameter: Option<f32>) -> Self {
        self.size = diameter;
        self
    }

    pub fn label(mut self, label: Option<Arc<str>>) -> Self {
        self.label = label;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_background(Some(status_foreground(self.tone)));
        style.set_border(None);
        let layout = Arc::make_mut(&mut style.layout);
        if let Some(diameter) = self.size {
            let clamped = diameter.max(f32::default());
            layout.width = Some(LengthSpec::Px(clamped));
            layout.height = Some(LengthSpec::Px(clamped));
            layout.theme.width = None;
            layout.theme.height = None;
        } else {
            layout.width = Some(LengthSpec::Px(nana_ui_core::space::SM));
            layout.height = Some(LengthSpec::Px(nana_ui_core::space::SM));
            let step = crate::theme_intent::space(nana_ui_core::SpacingStep::Sm);
            layout.theme.width = Some(step.clone());
            layout.theme.height = Some(step);
        }
        layout.flex_shrink = Some(f32::default());
        layout.border_width = Some(f32::default());
        layout.border_radius = Some(nana_ui_core::FULL_RADIUS);
        layout.theme.border_radius =
            Some(nana_ui_core::ThemeToken::Radius(nana_ui_core::RadiusTier::Full).into());
        style
    }
}

impl ComponentView for StatusDot {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::STATUS_DOT.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "status-dot".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_widget_visual(
            id,
            world,
            mutations,
            "",
            self.effective_style(),
            StatusDotVisual {
                tone: self.tone,
                size: self.size,
            },
            false,
            AccessibilityState {
                role: AccessibilityRole::Text,
                label: self.label.clone(),
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual state for [`StatusDot`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusDotVisual {
    pub tone: nana_ui_core::StatusTone,
    pub size: Option<f32>,
}

impl WidgetVisual for StatusDotVisual {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_STATUS)
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn paint(&self, _ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        WidgetPaintOutput::new()
    }
}

/// Inline validation feedback whose semantic intent is available to every backend.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationMessage {
    pub message: Arc<str>,
    pub intent: nana_ui_core::ValidationIntent,
    pub compact: bool,
    pub style: NodeStyle,
}

impl ValidationMessage {
    pub fn new(message: impl Into<Arc<str>>, intent: nana_ui_core::ValidationIntent) -> Self {
        Self {
            message: message.into(),
            intent,
            compact: true,
            style: NodeStyle::default(),
        }
    }

    pub fn intent(mut self, intent: nana_ui_core::ValidationIntent) -> Self {
        self.intent = intent;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(match self.intent {
            nana_ui_core::ValidationIntent::Warning => SemanticColorRole::Warning,
            nana_ui_core::ValidationIntent::Danger => SemanticColorRole::Danger,
        }));
        let layout = Arc::make_mut(&mut style.layout);
        // The dot and its gap are content parts (#205); the message keeps
        // no left inset of its own.
        layout.padding_left = Some(LengthSpec::Px(0.0));
        layout.theme.padding_left = None;
        crate::theme_intent::font(
            layout,
            if self.compact {
                nana_ui_core::TypeRole::Hint
            } else {
                nana_ui_core::TypeRole::Meta
            },
        );
        layout.font_weight = None;
        style
    }
}

impl ComponentView for ValidationMessage {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::VALIDATION_MESSAGE.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "validation-message".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_widget_visual(
            id,
            world,
            mutations,
            self.message.as_ref(),
            self.effective_style(),
            ValidationMessageVisual {
                message: Arc::clone(&self.message),
                intent: self.intent,
                compact: self.compact,
            },
            false,
            AccessibilityState {
                role: AccessibilityRole::Text,
                label: Some(Arc::clone(&self.message)),
                invalid: true,
                ..AccessibilityState::default()
            },
        );
    }
}

/// Visual state for [`ValidationMessage`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct ValidationMessageVisual {
    pub message: Arc<str>,
    pub intent: nana_ui_core::ValidationIntent,
    pub compact: bool,
}

impl WidgetVisual for ValidationMessageVisual {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_STATUS)
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn intrinsic_chrome_content(&self, id: StableNodeId, world: &UiWorld) -> WidgetVisualContent {
        status_dot_intrinsic(self.compact, id, world, false)
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(status_dot_content_parts(
            self.compact,
            false,
            id,
            world,
            content,
        ))
    }

    fn node_text_max_width(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _layout: LayoutBox,
        available_width: f32,
        available_height: f32,
    ) -> Option<f32> {
        Some(status_dot_max_width(
            self.compact,
            false,
            id,
            world,
            available_width,
            available_height,
        ))
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let indicator = ctx
            .content_part(LayoutPartKind::LeadingContent)
            .unwrap_or(LayoutBox {
                width: 0.0,
                height: 0.0,
                ..ctx.content
            });
        let label_bounds = ctx
            .content_part(LayoutPartKind::TextContent)
            .unwrap_or(ctx.content);
        let foreground = ctx
            .style_model
            .color(match self.intent {
                nana_ui_core::ValidationIntent::Warning => SemanticColorRole::Warning,
                nana_ui_core::ValidationIntent::Danger => SemanticColorRole::Danger,
            })
            .as_rgba_array();
        let wraps = ctx.source_style.layout.text_wraps();
        let mut text = widget_text_region(
            &ComponentTextRegion {
                bounds: label_bounds,
                content: TextValue::from(Arc::clone(&self.message)),
                color: Some(foreground.into()),
                font_size: ctx.style.font_size,
                font_weight: ctx.style.font_weight,
            },
            TextHorizontalAlignment::Start,
            ctx.source_style.layout.uses_text_ellipsis(),
        );
        text.wrap = wraps;
        text.vertical_alignment = if wraps {
            TextVerticalAlignment::Top
        } else {
            TextVerticalAlignment::Center
        };
        text.max_lines = ctx
            .source_style
            .layout
            .resolved_line_clamp()
            .map(usize::from);

        let mut out = WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            ..WidgetPaintOutput::new()
        };
        out.push(2, WidgetPaintOp::Text(text));
        out.push(
            3,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: indicator,
                border: Some((foreground.into(), 1.0)),
                corner_radius: [999.0; 4],
                ..WidgetQuad::default()
            }),
        );
        out
    }
}

/// A flat feedback surface with intrinsic semantic content and an optional
/// application-owned action child.
#[derive(Debug, Clone, PartialEq)]
pub struct EmptyState {
    pub title: Arc<str>,
    pub message: Option<Arc<str>>,
    pub icon: Option<Icon>,
    pub compact: bool,
    pub action: Option<StableNodeId>,
    pub style: NodeStyle,
}

impl EmptyState {
    pub fn new(title: impl Into<Arc<str>>) -> Self {
        Self {
            title: title.into(),
            message: None,
            icon: None,
            compact: false,
            action: None,
            style: NodeStyle::default(),
        }
    }

    pub fn message(mut self, message: impl Into<Arc<str>>) -> Self {
        self.message = Some(message.into());
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Declare an action child identity. Mount it through
    /// [`crate::AppContext::set_empty_state_action`].
    pub fn action_child(mut self, action: StableNodeId) -> Self {
        self.action = Some(action);
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_background(None);
        style.set_border(None);
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Percent(100.0));
        // A flex column: icon, title, message and action keep their own
        // widths and line up centred (or at the start when compact).
        layout
            .display
            .get_or_insert(nana_ui_core::DisplaySpec::Flex);
        layout.direction = Some(FlexDirection::Column);
        layout.align_items = if self.compact {
            AlignSpec::Start
        } else {
            AlignSpec::Center
        };
        layout.gap = Some(LengthSpec::Px(0.0));
        // Surface padding follows the spacing scale; a caller that declares its
        // own keeps it. A longhand outranks the `padding` shorthand when the
        // box resolves, so an edge the shorthand covers takes no default.
        let (horizontal, vertical) = if self.compact {
            (nana_ui_core::space::SM, nana_ui_core::space::MD)
        } else {
            (nana_ui_core::space::XXXL, nana_ui_core::space::PAGE)
        };
        crate::theme_intent::font(
            layout,
            if self.compact {
                nana_ui_core::TypeRole::Meta
            } else {
                nana_ui_core::TypeRole::Body
            },
        );
        crate::theme_intent::weight(layout, nana_ui_core::TextWeight::Semibold);
        if layout.padding.is_none() && layout.padding_left.is_none() {
            layout.padding_left = Some(LengthSpec::Px(horizontal));
            layout.theme.padding_left = Some(crate::theme_intent::space(if self.compact {
                nana_ui_core::SpacingStep::Sm
            } else {
                nana_ui_core::SpacingStep::Xxxl
            }));
        }
        if layout.padding.is_none() && layout.padding_right.is_none() {
            layout.padding_right = Some(LengthSpec::Px(horizontal));
            layout.theme.padding_right = Some(crate::theme_intent::space(if self.compact {
                nana_ui_core::SpacingStep::Sm
            } else {
                nana_ui_core::SpacingStep::Xxxl
            }));
        }
        // The icon, title and message are laid out inside it, before the
        // action (#385), not written into it.
        if layout.padding.is_none() && layout.padding_top.is_none() {
            layout.padding_top = Some(LengthSpec::Px(vertical));
            layout.theme.padding_top = Some(crate::theme_intent::space(if self.compact {
                nana_ui_core::SpacingStep::Md
            } else {
                nana_ui_core::SpacingStep::Page
            }));
        }
        if layout.padding.is_none() && layout.padding_bottom.is_none() {
            layout.padding_bottom = Some(LengthSpec::Px(vertical));
            layout.theme.padding_bottom = Some(crate::theme_intent::space(if self.compact {
                nana_ui_core::SpacingStep::Md
            } else {
                nana_ui_core::SpacingStep::Page
            }));
        }
        layout.border_width = Some(0.0);
        style
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct EmptyStateGeometry {
    pub root_clip: LayoutBox,
    pub content_clip: LayoutBox,
    pub icon: Option<(Icon, LayoutBox, [f32; 4])>,
    pub title: ComponentTextRegion,
    pub message: Option<ComponentTextRegion>,
    pub action: Option<LayoutBox>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmptyStateVisual {
    pub title: Arc<str>,
    pub message: Option<Arc<str>>,
    pub icon: Option<Icon>,
    pub compact: bool,
    pub action: Option<StableNodeId>,
}

impl EmptyStateVisual {
    pub(crate) fn geometry_in(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        bounds: LayoutBox,
        content: LayoutBox,
        style_model: nana_ui_core::StyleModelRef,
        secondary: [f32; 4],
    ) -> EmptyStateGeometry {
        let band = content;
        let typography = world.theme().typography();
        let (title_size, message_size) = if self.compact {
            (typography.meta, typography.hint)
        } else {
            (typography.body, typography.meta)
        };
        let part = |kind| {
            world.content_part_box(id, kind).unwrap_or(LayoutBox {
                width: 0.0,
                height: 0.0,
                ..band
            })
        };
        let icon = self.icon.map(|icon| {
            (
                icon,
                part(LayoutPartKind::LeadingContent),
                style_model.color(SemanticColorRole::Faint).as_rgba_array(),
            )
        });
        let title = ComponentTextRegion {
            bounds: part(LayoutPartKind::Header),
            content: Arc::clone(&self.title).into(),
            color: Some(if self.compact {
                secondary.into()
            } else {
                style_model
                    .color(SemanticColorRole::Text)
                    .as_rgba_array()
                    .into()
            }),
            font_size: title_size,
            font_weight: Some(typography.semibold),
        };
        let message = self.message.as_ref().map(|message| ComponentTextRegion {
            bounds: part(LayoutPartKind::Detail),
            content: Arc::clone(message).into(),
            color: Some(secondary.into()),
            font_size: message_size,
            font_weight: None,
        });
        EmptyStateGeometry {
            root_clip: bounds,
            // A line's ink may hang past its line box, and the content box
            // ends with the last line: the padding under it is room for that.
            content_clip: LayoutBox {
                y: bounds.y,
                height: bounds.height,
                ..band
            },
            icon,
            title,
            message,
            action: self
                .action
                .and_then(|action| world.component_layout_box(action)),
        }
    }
}

impl WidgetVisual for EmptyStateVisual {
    fn retained_text(&self) -> crate::RetainedText {
        crate::RetainedText::EmptyState
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::EFFECT)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_DIALOG)
    }

    fn measures_text(&self) -> bool {
        true
    }

    fn role(&self) -> crate::VisualRole {
        crate::VisualRole::CLIPS_DESCENDANTS.union(crate::VisualRole::OWNS_INTRINSIC_TEXT)
    }

    fn layout_theme_invalidation_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::RECIPE_DIALOG
    }

    fn shape_intrinsic_text(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        style: &ComputedStyle,
        layout_pass: bool,
        shaper: &mut dyn FnMut(
            &crate::TextContent,
            &ComputedStyle,
            crate::TextShapeConstraints,
        ) -> Result<crate::TextMetrics, crate::UiWorldError>,
    ) -> Result<Option<Box<dyn FnOnce(&mut UiWorld, bool) -> bool>>, crate::UiWorldError> {
        let max_width = if layout_pass {
            let Some(layout) = world.component_layout_box(id) else {
                return Ok(None);
            };
            Some(
                world
                    .component_content_box(id)
                    .map_or(layout.width, |content| content.width),
            )
        } else {
            None
        };
        let typography = world.node_theme(id).typography();
        let mut title_style = style.clone();
        title_style.font_size = if self.compact {
            typography.meta
        } else {
            typography.body
        };
        title_style.font_weight = Some(typography.semibold);
        title_style.line_height = None;
        let mut message_style = style.clone();
        message_style.font_size = if self.compact {
            typography.hint
        } else {
            typography.meta
        };
        message_style.font_weight = None;
        message_style.line_height = None;
        let constraints = crate::TextShapeConstraints {
            max_width,
            wrap: max_width.is_some(),
            shaping: crate::TextShaping::Auto,
            ..crate::TextShapeConstraints::default()
        };
        let title = shaper(
            &crate::TextContent {
                value: self.title.to_string().into(),
            },
            &title_style,
            constraints,
        )?;
        let message = match self.message.as_ref() {
            Some(message) => Some(shaper(
                &crate::TextContent {
                    value: message.to_string().into(),
                },
                &message_style,
                constraints,
            )?),
            None => None,
        };
        let intrinsic = crate::components::EmptyStateTextPresentation { title, message };
        Ok(Some(Box::new(
            move |world: &mut UiWorld, is_layout_pass| {
                let updated = world.apply_empty_state_text_presentation(id, intrinsic);
                is_layout_pass && updated
            },
        )))
    }

    fn text_visual_key(&self) -> Option<(std::any::TypeId, u64)> {
        Some((std::any::TypeId::of::<Self>(), 0))
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        let inputs = world.empty_state_inputs(id)?;
        let presentation = world.empty_state_text(id).copied().unwrap_or_default();
        let size = |metrics: crate::TextMetrics| {
            crate::layout_engine::Size::new(metrics.width, metrics.height)
        };
        let message = self
            .message
            .as_ref()
            .map(|_| size(presentation.message.unwrap_or_default()));
        Some(empty_state_parts(
            content,
            inputs,
            size(presentation.title),
            message,
        ))
    }

    fn leading_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
    ) -> Option<crate::layout_engine::parts::LeadingParts> {
        let inputs = world.empty_state_inputs(id)?;
        let presentation = world.empty_state_text(id).copied().unwrap_or_default();
        let size = |metrics: crate::TextMetrics| {
            crate::layout_engine::Size::new(metrics.width, metrics.height)
        };
        Some(crate::layout_engine::parts::LeadingParts {
            axis: FlexDirection::Column,
            extent: inputs.block_height(size(presentation.title), presentation.message.map(size)),
            breadth: 0.0,
            end: false,
        })
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let geom = self.geometry_in(
            ctx.id,
            ctx.world,
            ctx.bounds,
            ctx.content,
            ctx.style_model,
            ctx.secondary_text_color(),
        );
        let mut output = WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            ..Default::default()
        };
        // Each wrapped line sits as its block does: centered, or at the start
        // edge when compact.
        let align = if self.compact {
            TextHorizontalAlignment::Start
        } else {
            TextHorizontalAlignment::Center
        };
        let mut title = widget_text_region(&geom.title, align, false);
        title.wrap = true;
        title.vertical_alignment = TextVerticalAlignment::Top;
        title.line_height = Some(None);
        output.push_tagged(
            WidgetTaggedOp::new(2, WidgetPaintOp::Text(title)).with_extra_clip(geom.content_clip),
        );
        if let Some((icon, bounds, color)) = geom.icon {
            output.push_tagged(
                WidgetTaggedOp::new(
                    3,
                    WidgetPaintOp::Icon(WidgetIcon {
                        bounds,
                        glyph: crate::WidgetGlyph::Icon(icon),
                        color: Some(color.into()),
                        align_to_adjacent_text: false,
                    }),
                )
                .with_extra_clip(geom.content_clip),
            );
        }
        if let Some(message_region) = &geom.message {
            let mut message = widget_text_region(message_region, align, false);
            message.wrap = true;
            message.vertical_alignment = TextVerticalAlignment::Top;
            message.line_height = Some(None);
            output.push_tagged(
                WidgetTaggedOp::new(4, WidgetPaintOp::Text(message))
                    .with_extra_clip(geom.content_clip),
            );
        }
        output
    }
}

impl ComponentView for EmptyState {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::EMPTY_STATE.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "empty-state".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        project_widget_visual(
            id,
            world,
            mutations,
            "",
            self.effective_style(),
            EmptyStateVisual {
                title: Arc::clone(&self.title),
                message: self.message.clone(),
                icon: self.icon,
                compact: self.compact,
                action: self.action,
            },
            false,
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.title)),
                value: self.message.clone(),
                ..AccessibilityState::default()
            },
        );
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ValueEmphasis {
    Muted,
    Normal,
    #[default]
    Strong,
}

/// A compact label/value summary: label start-aligned, value end-aligned on one row.
/// An optional application-owned action child sits after the value.
/// The parent remains non-interactive; only the mounted child owns activation.
#[derive(Debug, Clone, PartialEq)]
pub struct LabeledValue {
    pub label: Arc<str>,
    pub value: Arc<str>,
    /// Optional secondary hint rendered below the label/value line and exposed
    /// as assistive description.
    pub hint: Option<Arc<str>>,
    /// Treat the value as a read-only path, with middle elision and full tooltip.
    pub value_is_path: bool,
    /// Draw a value that reads as a number, or a number and its unit, in
    /// steps; see [`Self::measured`].
    pub measured: bool,
    pub emphasis: ValueEmphasis,
    pub compact: bool,
    /// An existing child view. No icon or action behavior is synthesized.
    pub action: Option<StableNodeId>,
    pub style: NodeStyle,
}

impl LabeledValue {
    pub fn new(label: impl Into<Arc<str>>, value: impl Into<Arc<str>>) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            hint: None,
            value_is_path: false,
            measured: false,
            emphasis: ValueEmphasis::Strong,
            compact: true,
            action: None,
            style: NodeStyle::default(),
        }
    }

    /// Attach a muted explanatory hint below the label/value line (empty
    /// clears it).
    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        let hint = hint.into();
        self.hint = (!hint.is_empty()).then_some(hint);
        self
    }

    pub fn path_value(mut self, path: impl Into<Arc<str>>) -> Self {
        self.value = path.into();
        self.value_is_path = true;
        self
    }

    /// Treat the value as a reading: `59.9 fps` keeps the whole part at the
    /// value's emphasis, steps the decimals back, and writes the unit small
    /// and muted in a column of its own, so the digits of stacked readings
    /// line up. A limit after a slash (`60.1 / 60 fps`) steps back with the
    /// decimals. Digits are tabular. Any other value (`1920×1080`, a word)
    /// is drawn whole, and so is one its row has no room for. The value stays one
    /// string for assistive technology.
    pub fn measured(mut self, measured: bool) -> Self {
        self.measured = measured;
        self
    }

    pub fn emphasis(mut self, emphasis: ValueEmphasis) -> Self {
        self.emphasis = emphasis;
        self
    }

    pub fn compact(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    /// Declare an action child identity. Use
    /// [`crate::AppContext::set_labeled_value_action`] to validate and mount it.
    pub fn action_child(mut self, action: StableNodeId) -> Self {
        self.action = Some(action);
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(SemanticColorRole::Text));
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Percent(100.0));
        layout.direction = Some(FlexDirection::Row);
        layout.justify_content = if self.action.is_some() {
            JustifySpec::End
        } else {
            JustifySpec::SpaceBetween
        };
        layout.align_items = AlignSpec::Center;
        // A row as tall as a small (compact) or medium control, its label
        // and value a step apart: both named so the installed theme decides.
        let (row, gap) = if self.compact {
            (
                nana_ui_core::ControlSize::Small,
                nana_ui_core::SpacingStep::Xs,
            )
        } else {
            (
                nana_ui_core::ControlSize::Medium,
                nana_ui_core::SpacingStep::Md,
            )
        };
        layout.min_height = Some(LengthSpec::Px(row.height_in(nana_ui_core::UI_METRICS)));
        layout.gap = Some(LengthSpec::Px(
            nana_ui_core::SpacingTokens::DEFAULT.resolve(gap),
        ));
        // A step the application named on its own style still wins.
        if layout.theme.min_height.is_none() {
            layout.theme.min_height = Some(nana_ui_core::ThemeToken::Control(row).into());
        }
        if layout.theme.gap.is_none() {
            layout.theme.gap = Some(crate::theme_intent::space(gap));
        }
        style
    }
}

impl ComponentView for LabeledValue {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::LABELED_VALUE.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Element {
            tag: "labeled-value".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        let value_role = match self.emphasis {
            ValueEmphasis::Muted => SemanticColorRole::Muted,
            ValueEmphasis::Normal | ValueEmphasis::Strong => SemanticColorRole::Text,
        };
        let value_weight = match self.emphasis {
            ValueEmphasis::Muted => 400,
            ValueEmphasis::Normal => 500,
            ValueEmphasis::Strong => 600,
        };
        let mut style = self.effective_style();
        if self.hint.is_some() {
            let theme = world.node_theme(id);
            let typography = theme.typography();
            let spacing = theme.spacing();
            let layout = Arc::make_mut(&mut style.layout);
            let base = match layout.min_height {
                Some(LengthSpec::Px(px)) => px,
                _ => f32::default(),
            };
            let hint_band = typography.line + spacing.xxs;
            layout.min_height = Some(LengthSpec::Px(base + hint_band));
        }
        let pointer_events = self.value_is_path && !self.value.is_empty();
        project_widget_visual(
            id,
            world,
            mutations,
            "",
            style,
            LabeledValueVisual {
                label: Arc::clone(&self.label),
                value: Arc::clone(&self.value),
                hint: self.hint.clone(),
                value_is_path: self.value_is_path,
                measured: self.measured && !self.value_is_path,
                value_role,
                value_weight,
                compact: self.compact,
                action: self.action,
            },
            pointer_events,
            AccessibilityState {
                role: AccessibilityRole::Generic,
                label: Some(Arc::clone(&self.label)),
                description: self.hint.clone(),
                value: Some(Arc::clone(&self.value)),
                ..AccessibilityState::default()
            },
        );
    }
}

/// The longest unit a reading takes, in characters: anything longer is a
/// sentence that happens to start with a number.
const READING_UNIT_CHARS: usize = 6;
/// The least width of the unit column, in ems of the unit's own size: wide
/// enough for `fps`, `GiB` and `ms` to share one edge.
const READING_UNIT_EMS: f32 = 2.0;

/// A number and its unit, as [`LabeledValue::measured`] draws them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reading<'a> {
    /// Sign and whole part, group separators included.
    whole: &'a str,
    /// The decimals and the limit the number is read against, as written
    /// (`.1 / 60`); may be empty.
    tail: &'a str,
    /// May be empty.
    unit: &'a str,
    /// The text sets the unit off with a space (`60 fps`, not `85%`).
    spaced: bool,
}

impl<'a> Reading<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let text = text.trim();
        let (whole, decimals) = number_lengths(text)?;
        let mut number = whole + decimals;
        if let Some(limit) = text[number..].trim_start().strip_prefix('/') {
            let limit = limit.trim_start();
            if let Some((limit_whole, limit_decimals)) = number_lengths(limit) {
                number = text.len() - limit.len() + limit_whole + limit_decimals;
            }
        }
        let unit = &text[number..];
        let spaced = unit.starts_with(char::is_whitespace);
        let unit = unit.trim_start();
        let is_unit = unit.chars().count() <= READING_UNIT_CHARS
            && unit
                .chars()
                .all(|c| (c.is_alphabetic() && !c.is_numeric()) || "/%°²³".contains(c))
            && !unit.starts_with('/');
        is_unit.then_some(Self {
            whole: &text[..whole],
            tail: &text[whole..number],
            unit,
            spaced,
        })
    }
}

/// Lengths of the whole part (its sign included) and of the decimals (their
/// point included) of the number `text` starts with.
fn number_lengths(text: &str) -> Option<(usize, usize)> {
    let digits = text.strip_prefix(['+', '-', '\u{2212}']).unwrap_or(text);
    let run = |text: &str, group: bool| {
        text.find(|c: char| !(c.is_ascii_digit() || group && c == ','))
            .unwrap_or(text.len())
    };
    let whole = run(digits, true);
    if !digits.starts_with(|c: char| c.is_ascii_digit()) || digits[..whole].ends_with(',') {
        return None;
    }
    let decimals = match digits[whole..]
        .strip_prefix('.')
        .map(|rest| run(rest, false))
    {
        None | Some(0) => 0,
        Some(len) => len + 1,
    };
    Some((text.len() - digits.len() + whole, decimals))
}

/// Widths of a [`Reading`]'s pieces, left to right.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ReadingWidths {
    whole: f32,
    tail: f32,
    gap: f32,
    unit: f32,
}

impl ReadingWidths {
    fn total(self) -> f32 {
        self.whole + self.tail + self.gap + self.unit
    }
}

/// Visual state for [`LabeledValue`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct LabeledValueVisual {
    pub label: Arc<str>,
    pub value: Arc<str>,
    pub hint: Option<Arc<str>>,
    pub value_is_path: bool,
    /// The value is drawn as a reading; see [`LabeledValue::measured`].
    pub measured: bool,
    pub value_role: SemanticColorRole,
    pub value_weight: u16,
    pub compact: bool,
    pub action: Option<StableNodeId>,
}

impl LabeledValueVisual {
    /// One weight step below the value's own, for a reading's tail.
    fn tail_weight(&self, typography: nana_ui_core::TypographyTokens) -> u16 {
        self.value_weight
            .saturating_sub(100)
            .max(typography.regular)
    }

    fn reading(
        &self,
        measure: &crate::text_width::ChromeTextMeasure<'_>,
        theme: &nana_ui_core::CompiledTheme,
    ) -> Option<(Reading<'_>, ReadingWidths)> {
        let reading = Reading::parse(self.measured.then_some(&*self.value)?)?;
        let typography = theme.typography();
        let number = |text, weight| match text {
            "" => 0.0,
            text => measure.tabular_width(text, typography.meta, Some(weight)),
        };
        let (gap, unit) = if reading.unit.is_empty() {
            (0.0, 0.0)
        } else {
            let space = theme.spacing().xs;
            let column = measure
                .width(reading.unit, typography.hint, Some(typography.regular))
                .max(typography.hint * READING_UNIT_EMS);
            // A unit written against its number stays there; the column is
            // as wide either way, so the digits still line up.
            if reading.spaced {
                (space, column)
            } else {
                (0.0, space + column)
            }
        };
        let widths = ReadingWidths {
            whole: number(reading.whole, self.value_weight),
            tail: number(reading.tail, self.tail_weight(typography)),
            gap,
            unit,
        };
        Some((reading, widths))
    }
}

#[cfg(test)]
impl LabeledValueVisual {
    pub(crate) fn in_world(world: &UiWorld, id: StableNodeId) -> Option<&Self> {
        world.widget_visual_as::<Self>(id)
    }
}

impl WidgetVisual for LabeledValueVisual {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::PALETTE
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
    }

    fn measures_text(&self) -> bool {
        true
    }

    fn auto_tooltip(&self) -> Option<Arc<str>> {
        (self.value_is_path && !self.value.is_empty()).then(|| Arc::clone(&self.value))
    }

    fn content_layout_changed(&self, prev: Option<&dyn Any>) -> bool {
        match prev.and_then(|any| any.downcast_ref::<Self>()) {
            Some(old) => {
                (
                    &self.label,
                    &self.value,
                    &self.hint,
                    self.value_weight,
                    self.measured,
                    self.compact,
                    self.action,
                ) != (
                    &old.label,
                    &old.value,
                    &old.hint,
                    old.value_weight,
                    old.measured,
                    old.compact,
                    old.action,
                )
            }
            None => true,
        }
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn parts_placement_only(&self, prev: &dyn Any) -> bool {
        prev.is::<Self>()
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        let reverse = world.right_to_left(id);
        let node_theme = world.node_theme(id);
        let spacing = node_theme.spacing();
        let typography = node_theme.typography();
        let gap = if self.compact { spacing.xs } else { spacing.md };
        let action = self
            .action
            .filter(|slot| {
                world
                    .node_style(*slot)
                    .is_none_or(|style| !style.layout.omits_box())
            })
            .and_then(|slot| world.layout_box_from(id, slot));
        let mut area = content;
        if let Some(action) = action {
            if reverse {
                area.x = (action.x + action.width + gap).min(content.x + content.width);
                area.width = (content.x + content.width - area.x).max(0.0);
            } else {
                area.width = (action.x - gap - content.x).max(0.0).min(content.width);
            }
        }
        let measure = world.chrome_text_measure(id);
        let label_size = typography.hint;
        let value_size = typography.meta;
        let hint_band = if self.hint.is_some() {
            typography.line + spacing.xxs
        } else {
            f32::default()
        };
        let top_area = if self.hint.is_some() {
            LayoutBox {
                height: (area.height - hint_band).max(typography.line),
                ..area
            }
        } else {
            area
        };
        let mut parts = paired_text_parts(
            top_area,
            crate::layout_engine::Size::new(
                if self.label.is_empty() {
                    0.0
                } else {
                    measure.width(&self.label, label_size, None)
                },
                label_size * 1.2,
            ),
            crate::layout_engine::Size::new(
                self.reading(&measure, node_theme).map_or_else(
                    || measure.width(&self.value, value_size, Some(self.value_weight)),
                    |(_, widths)| widths.total(),
                ),
                value_size * 1.2,
            ),
            gap,
            spacing.xxxl,
            reverse,
        );
        if self.hint.is_some() {
            let hint_box = LayoutBox {
                x: area.x,
                y: top_area.y + top_area.height + spacing.xxs,
                width: area.width,
                height: typography
                    .line
                    .min((area.height - top_area.height).max(f32::default())),
            };
            parts = crate::layout_engine::parts::content_parts([
                parts.first().copied().flatten(),
                parts.get(1).copied().flatten(),
                Some(crate::LayoutPart::new(LayoutPartKind::Hint, hint_box)),
            ]);
        }
        Some(parts)
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let mut out = WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            ..WidgetPaintOutput::new()
        };
        let parts = ctx.content_parts();
        let Some(label_bounds) =
            crate::layout_engine::parts::part_bounds(&parts, LayoutPartKind::Label)
        else {
            return out;
        };
        let Some(value_bounds) =
            crate::layout_engine::parts::part_bounds(&parts, LayoutPartKind::Value)
        else {
            return out;
        };
        let value_size = ctx.theme.typography().meta;
        let value_text: TextValue = if self.value_is_path {
            let measure = ctx.world.chrome_text_measure(ctx.id);
            crate::path_text::shorten_path(&self.value, value_bounds.width, |text| {
                measure.width(text, value_size, Some(self.value_weight))
            })
            .into()
        } else {
            TextValue::from(Arc::clone(&self.value))
        };
        out.push(
            2,
            WidgetPaintOp::Text(widget_text_region(
                &ComponentTextRegion {
                    bounds: label_bounds,
                    content: TextValue::from(Arc::clone(&self.label)),
                    color: Some(
                        (ctx.style_model
                            .color(SemanticColorRole::Faint)
                            .as_rgba_array())
                        .into(),
                    ),
                    font_size: ctx.theme.typography().hint,
                    font_weight: None,
                },
                TextHorizontalAlignment::Start,
                true,
            )),
        );
        let measure = ctx.world.chrome_text_measure(ctx.id);
        let color = |role| Some(ctx.style_model.color(role).as_rgba_array().into());
        if let Some((reading, widths)) = self
            .reading(&measure, ctx.theme)
            .filter(|(_, widths)| widths.total() <= value_bounds.width + 0.5)
        {
            let typography = ctx.theme.typography();
            let mut x = value_bounds.x + value_bounds.width - widths.total();
            for (slot, text, width, gap, role, size, weight) in [
                (
                    3,
                    reading.whole,
                    widths.whole,
                    0.0,
                    self.value_role,
                    value_size,
                    self.value_weight,
                ),
                (
                    5,
                    reading.tail,
                    widths.tail,
                    widths.gap,
                    SemanticColorRole::Muted,
                    value_size,
                    self.tail_weight(typography),
                ),
                (
                    6,
                    reading.unit,
                    widths.unit,
                    0.0,
                    SemanticColorRole::Muted,
                    typography.hint,
                    typography.regular,
                ),
            ] {
                if !text.is_empty() {
                    let mut region = widget_text_region(
                        &ComponentTextRegion {
                            bounds: LayoutBox {
                                x,
                                width,
                                ..value_bounds
                            },
                            content: TextValue::from(text),
                            color: color(role),
                            font_size: size,
                            font_weight: Some(weight),
                        },
                        // Widths round up to a pixel: the whole part leans on
                        // its decimals so no sliver opens between them.
                        if slot == 3 {
                            TextHorizontalAlignment::End
                        } else {
                            TextHorizontalAlignment::Start
                        },
                        false,
                    );
                    region.tabular_nums = true;
                    out.push(slot, WidgetPaintOp::Text(region));
                }
                x += width + gap;
            }
        } else {
            let mut region = widget_text_region(
                &ComponentTextRegion {
                    bounds: value_bounds,
                    content: value_text,
                    color: color(self.value_role),
                    font_size: value_size,
                    font_weight: Some(self.value_weight),
                },
                TextHorizontalAlignment::End,
                true,
            );
            region.tabular_nums = self.measured;
            out.push(3, WidgetPaintOp::Text(region));
        }
        if let Some(hint) = self.hint.as_ref()
            && let Some(hint_bounds) =
                crate::layout_engine::parts::part_bounds(&parts, LayoutPartKind::Hint)
        {
            out.push(
                4,
                WidgetPaintOp::Text(widget_text_region(
                    &ComponentTextRegion {
                        bounds: hint_bounds,
                        content: TextValue::from(Arc::clone(hint)),
                        color: Some(
                            (ctx.style_model
                                .color(SemanticColorRole::Faint)
                                .as_rgba_array())
                            .into(),
                        ),
                        font_size: ctx.theme.typography().hint,
                        font_weight: None,
                    },
                    TextHorizontalAlignment::Start,
                    true,
                )),
            );
        }
        out
    }
}

#[cfg(test)]
const PROGRESS_GIRTH: f32 = nana_ui_core::space::SM;
const PROGRESS_GAP: f32 = nana_ui_core::space::SM;
/// How much of its colour a still indeterminate fill keeps: faint enough
/// that a full track cannot be read as "done".
pub(crate) const PROGRESS_STILL_ALPHA: f32 = 0.35;
const SPINNER_DEFAULT_SIZE: f32 = nana_ui_core::space::XXL;
const SPINNER_GAP: f32 = nana_ui_core::space::SM;

fn sanitize_progress_max(max: f64) -> f64 {
    if max.is_finite() && max > 0.0 {
        max
    } else {
        f64::MIN_POSITIVE
    }
}

fn sanitize_spinner_size(size: f32) -> f32 {
    if size.is_finite() && size > 0.0 {
        size
    } else {
        SPINNER_DEFAULT_SIZE
    }
}

/// Cancel request from a cancellable progress control. Progress does not own a timer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProgressCancelled;

/// What a progress bar's fill shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ProgressMode {
    /// `value / max` of the track, from its start.
    Value,
    /// The extent is unknown: a segment sweeps along the track, `phase` of
    /// the way through one pass (`0.0..=1.0`).
    Sweep { phase: f32 },
    /// The extent is unknown and motion is reduced: a faint fill across the
    /// whole track, which cannot be read as an amount.
    Still,
}

/// Progress track (Subtle rail, Accent fill, 6px girth): determinate, or
/// indeterminate while the task's extent is unknown.
///
/// Optional cancel is a real hit target.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub value: f64,
    pub max: f64,
    pub label: Option<Arc<str>>,
    pub cancellable: bool,
    /// The extent is unknown: a segment sweeps along the track instead of a
    /// fill standing for `value`, and assistive technology hears a busy bar
    /// with no amount. Under reduced motion the sweep holds still as a faint
    /// fill across the track.
    pub indeterminate: bool,
    /// The track's thickness; `None`, or one that is not a positive number,
    /// follows the installed theme's small spacing step.
    pub thickness: Option<f32>,
    /// The track's colour; `None` is Subtle.
    pub track: Option<SemanticColorRole>,
    /// The fill's colour; `None` is the theme's Indicator recipe.
    pub fill: Option<SemanticColorRole>,
    /// `Some(role)` moves the fill to a new value over that role's duration;
    /// see [`Self::value_motion`](fn@Self::value_motion).
    pub value_motion: Option<nana_ui_core::MotionRole>,
    pub style: NodeStyle,
}

impl Progress {
    /// Playback longhands of the indeterminate sweep: pass after pass.
    pub(crate) const SWEEP_PLAYBACK: AnimationPlayback = AnimationPlayback {
        iteration_count: AnimationIteration::INFINITE,
        direction: AnimationDirection::Normal,
        fill_mode: AnimationFillMode::None,
        play_state: AnimationPlayState::Running,
        paused_at: None,
    };

    /// The sweep's timeline anchored at `start`, one pass every `pass`, or
    /// `None` when its hashed animation ID would be zero.
    pub(crate) fn sweep_animation(
        id: StableNodeId,
        start: Duration,
        pass: Duration,
        easing: Easing,
    ) -> Option<AnimationSpec> {
        let animation = component_animation_id(component_animation_kinds::PROGRESS, id)?;
        Some(AnimationSpec::new(
            animation,
            id,
            start,
            pass,
            crate::framework::COMPONENT_FRAME_INTERVAL,
            easing,
        ))
    }

    pub fn new(value: f64, max: f64) -> Self {
        Self {
            value,
            max: sanitize_progress_max(max),
            label: None,
            cancellable: false,
            indeterminate: false,
            thickness: None,
            track: None,
            fill: None,
            value_motion: None,
            style: NodeStyle::default(),
        }
    }

    pub fn label(mut self, label: impl Into<Arc<str>>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn cancellable(mut self, cancellable: bool) -> Self {
        self.cancellable = cancellable;
        self
    }

    /// Whether the task's extent is unknown: a sweep, and a busy bar with no
    /// amount, instead of the value.
    pub fn indeterminate(mut self, indeterminate: bool) -> Self {
        self.indeterminate = indeterminate;
        self
    }

    /// The track's thickness.
    pub fn thickness(mut self, thickness: f32) -> Self {
        self.thickness = Some(thickness);
        self
    }

    /// The track's colour.
    pub fn track(mut self, track: SemanticColorRole) -> Self {
        self.track = Some(track);
        self
    }

    /// Moves the fill to each new value over `role`'s duration on the
    /// theme's standard easing, instead of jumping to it. A value arriving on
    /// the way redirects the fill from where it is drawn. What assistive
    /// technology hears is the new value at once.
    ///
    /// For an amount that arrives in steps (files copied, storage used). A
    /// value written every frame (a playback position) leaves it off, which is
    /// the default: the fill would trail it. The first value a bar shows, a
    /// hidden bar and reduced motion settle at once.
    pub fn value_motion(mut self, role: nana_ui_core::MotionRole) -> Self {
        self.value_motion = Some(role);
        self
    }

    /// The fill's colour.
    pub fn fill(mut self, fill: SemanticColorRole) -> Self {
        self.fill = Some(fill);
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn resolved_max(&self) -> f64 {
        sanitize_progress_max(self.max)
    }

    fn explicit_thickness(&self) -> Option<f32> {
        self.thickness
            .filter(|thickness| thickness.is_finite() && *thickness > 0.0)
    }

    fn displayed_value(&self) -> f64 {
        let max = self.resolved_max();
        if self.value.is_finite() {
            self.value.clamp(0.0, max)
        } else {
            0.0
        }
    }

    fn value_ratio(&self) -> f32 {
        let ratio = (self.displayed_value() / self.resolved_max()) as f32;
        if ratio.is_finite() {
            ratio.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    fn effective_style(&self) -> NodeStyle {
        let mut style = self.style.clone();
        style.set_foreground(Some(SemanticColorRole::Text));
        style.set_background(Some(self.track.unwrap_or(SemanticColorRole::Subtle)));
        style.set_border(None);
        let layout = Arc::make_mut(&mut style.layout);
        // A bar fills its row unless its style says how wide it is.
        layout.width.get_or_insert(LengthSpec::Fill);
        // Padding the caller declared is kept; only the unset edges default to
        // zero. Boxes are border-box, so the declared padding is added to the
        // content height instead of squeezing the bar.
        for edge in [
            &mut layout.padding_left,
            &mut layout.padding_right,
            &mut layout.padding_top,
            &mut layout.padding_bottom,
        ] {
            if edge.is_none() {
                *edge = Some(LengthSpec::Px(0.0));
            }
        }
        // Its height is measured from its heading and track (#384): an
        // author's height is kept, and none is written for it.
        layout.direction = Some(FlexDirection::Column);
        layout.gap = Some(LengthSpec::Px(PROGRESS_GAP));
        layout.theme.gap = Some(crate::theme_intent::space(nana_ui_core::SpacingStep::Sm));
        layout.border_width = Some(0.0);
        if self.label.is_some() {
            crate::theme_intent::font(layout, nana_ui_core::TypeRole::Meta);
            crate::theme_intent::weight(layout, nana_ui_core::TextWeight::Medium);
        }
        style
    }
}

impl ComponentView for Progress {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::PROGRESS.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        activation: Some(crate::AppContext::cancel_progress),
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
            tag: "progress".into(),
        }
    }

    /// The sweep runs only while motion is not reduced: turning the
    /// preference either way starts or stops it, and changes what the fill
    /// shows.
    fn wants_reduced_motion_reproject() -> bool {
        true
    }

    fn wants_metrics_reproject() -> bool {
        true
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        // An indeterminate bar sweeps on its own, as a spinner turns: start
        // the timeline once for a freshly created or mounted node and never
        // restart a running one, so repeated projections cannot reset it. A
        // hidden bar generates no box and stops it, as does a determinate one
        // or reduced motion.
        let sweeping = self.indeterminate && !world.reduced_motion();
        let theme = world.node_theme(id);
        let pass = theme.duration(nana_ui_core::MotionRole::SkeletonPulse);
        let easing = theme.motion().easing(nana_ui_core::EasingRole::Linear);
        if let Some(spec) = Self::sweep_animation(id, Duration::ZERO, pass, easing) {
            let running = world.animation_is_active(spec.id);
            if sweeping && !self.style.layout.hidden {
                let startable = !world.contains(id) || world.is_mounted(id);
                if startable && !running {
                    mutations.start_animation_with_playback(spec, Self::SWEEP_PLAYBACK);
                }
            } else if running {
                mutations.stop_animation(spec.id);
            }
        }
        let value_ratio = self.value_ratio();
        // Only a bar already showing an amount moves to the next one, from
        // where it is drawn; `ProgressVisual::replaced_by` starts the track.
        let shown = world
            .widget_visual_as::<ProgressVisual>(id)
            .filter(|shown| shown.mode == ProgressMode::Value);
        let travel = component_animation_id(component_animation_kinds::PROGRESS_VALUE, id)
            .filter(|track| world.animation_is_active(*track));
        let moves = !self.indeterminate
            && !self.style.layout.hidden
            && !world.reduced_motion()
            && world.is_mounted(id)
            && self
                .value_motion
                .is_some_and(|role| !theme.duration(role).is_zero());
        let shown_ratio = match shown {
            // Drawn at the new amount already, there is nowhere to travel, and
            // a track still on its way elsewhere has to stop.
            Some(shown)
                if moves
                    && shown.shown_ratio != value_ratio
                    && (travel.is_some() || shown.value_ratio != value_ratio) =>
            {
                shown.shown_ratio
            }
            _ => {
                if let Some(track) = travel {
                    mutations.stop_animation(track);
                }
                value_ratio
            }
        };
        let mode = if !self.indeterminate {
            ProgressMode::Value
        } else if !sweeping {
            ProgressMode::Still
        } else {
            // The timeline writes the phase straight into the visual; a
            // projection carries it on rather than restarting the pass.
            match world.widget_visual_as::<ProgressVisual>(id) {
                Some(ProgressVisual {
                    mode: ProgressMode::Sweep { phase },
                    ..
                }) => ProgressMode::Sweep { phase: *phase },
                _ => ProgressMode::Sweep { phase: 0.0 },
            }
        };
        let accessibility = if self.indeterminate {
            // No amount to report: a busy bar, as `<progress>` without a
            // value reads.
            AccessibilityState {
                role: AccessibilityRole::ProgressIndicator,
                label: self.label.clone(),
                busy: true,
                ..AccessibilityState::default()
            }
        } else {
            let percent = (f64::from(self.value_ratio()) * 100.0).round();
            AccessibilityState {
                role: AccessibilityRole::ProgressIndicator,
                label: self.label.clone(),
                value: Some(Arc::from(format!("{percent:.0}%"))),
                numeric_minimum: Some(0.0),
                numeric_maximum: Some(self.resolved_max()),
                numeric_value: Some(self.displayed_value()),
                ..AccessibilityState::default()
            }
        };
        project_widget_visual(
            id,
            world,
            mutations,
            "",
            self.effective_style(),
            ProgressVisual {
                value_ratio,
                shown_ratio,
                value_motion: self.value_motion,
                label: self.label.clone(),
                cancellable: self.cancellable,
                mode,
                thickness: self
                    .explicit_thickness()
                    .unwrap_or(world.node_theme(id).spacing().sm),
                fill: self.fill,
            },
            false,
            accessibility,
        );
        let interaction = InteractionState {
            pointer_events: self.cancellable,
            focusable: self.cancellable,
        };
        if world.interaction(id) != Some(interaction) {
            mutations.set_interaction(id, interaction);
        }
    }
}

/// Visual state for [`Progress`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgressVisual {
    pub value_ratio: f32,
    /// How far the fill is drawn: `value_ratio`, or on its way there.
    pub shown_ratio: f32,
    /// See [`Progress::value_motion`](fn@Progress::value_motion).
    pub value_motion: Option<nana_ui_core::MotionRole>,
    pub label: Option<Arc<str>>,
    pub cancellable: bool,
    pub mode: ProgressMode,
    pub thickness: f32,
    pub fill: Option<SemanticColorRole>,
}

impl ProgressVisual {
    #[cfg_attr(not(test), allow(dead_code))]
    fn inputs(&self, world: &UiWorld) -> ProgressInputs {
        self.inputs_with_theme(world.theme())
    }

    fn inputs_for(&self, id: StableNodeId, world: &UiWorld) -> ProgressInputs {
        self.inputs_with_theme(world.node_theme(id))
    }

    fn inputs_with_theme(&self, theme: &nana_ui_core::CompiledTheme) -> ProgressInputs {
        let spacing = theme.spacing();
        ProgressInputs {
            label: self.label.as_ref().map(|_| theme.typography().meta),
            cancel: self.cancellable.then_some(spacing.page),
            cancel_gap: spacing.md,
            gap: spacing.sm,
            thickness: if self.thickness.is_finite() && self.thickness > 0.0 {
                self.thickness
            } else {
                spacing.sm
            },
        }
    }
}

impl WidgetVisual for ProgressVisual {
    fn replaced_by(
        &self,
        world: &mut UiWorld,
        id: StableNodeId,
        next: Option<&crate::WidgetVisualHandle>,
    ) -> crate::VisualReplace {
        if let Some(next) = next.and_then(|next| next.downcast_ref::<Self>())
            && let Some(role) = next.value_motion
            && next.mode == ProgressMode::Value
            && self.value_ratio != next.value_ratio
            && next.shown_ratio != next.value_ratio
        {
            let theme = world.node_theme(id);
            let duration = theme.duration(role);
            let easing = theme.motion().easing(nana_ui_core::EasingRole::Standard);
            world.start_component_track(
                id,
                component_animation_kinds::PROGRESS_VALUE,
                duration,
                easing,
                crate::AnimatableProperty::Progress,
                crate::MotionValue::Scalar(next.shown_ratio),
                crate::MotionValue::Scalar(next.value_ratio),
                crate::MotionInterrupt::Retarget,
                None,
            );
        }
        crate::VisualReplace::NONE
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn dyn_eq(&self, other: &dyn Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
            .union(nana_ui_core::ThemeDependencyMask::TYPOGRAPHY_ANY)
            .union(nana_ui_core::ThemeDependencyMask::METRICS)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_STATUS)
            .union(nana_ui_core::ThemeDependencyMask::RECIPE_PROGRESS)
    }

    fn is_valid(&self) -> bool {
        let phase = match self.mode {
            ProgressMode::Sweep { phase } => phase,
            _ => 0.0,
        };
        ![self.value_ratio, self.shown_ratio, phase]
            .iter()
            .any(|share| !share.is_finite() || !(0.0..=1.0).contains(share))
            && self.thickness.is_finite()
            && self.thickness > 0.0
    }

    fn visual_parts_read_theme(&self) -> bool {
        true
    }

    fn apply_animation_sample(
        &self,
        kind: u64,
        sample: &crate::AnimationSample,
    ) -> Option<crate::WidgetVisualHandle> {
        let mut next = self.clone();
        match (kind, self.mode) {
            (crate::component_animation_kinds::PROGRESS, ProgressMode::Sweep { .. }) => {
                next.mode = ProgressMode::Sweep {
                    phase: sample.progress,
                };
            }
            (crate::component_animation_kinds::PROGRESS_VALUE, ProgressMode::Value) => {
                next.shown_ratio = match sample.value {
                    crate::MotionValue::Scalar(ratio) => ratio.clamp(0.0, 1.0),
                    _ => self.value_ratio,
                };
            }
            _ => return None,
        }
        Some(crate::WidgetVisualHandle::new(next))
    }

    fn content_layout_changed(&self, prev: Option<&dyn Any>) -> bool {
        match prev.and_then(|any| any.downcast_ref::<Self>()) {
            Some(old) => {
                (self.label.is_some(), self.cancellable, self.thickness)
                    != (old.label.is_some(), old.cancellable, old.thickness)
            }
            None => true,
        }
    }

    fn clearing_changes_content_layout(&self) -> bool {
        true
    }

    fn invalidates_node_text_constraint(&self) -> bool {
        true
    }

    fn intrinsic_chrome_content(&self, id: StableNodeId, world: &UiWorld) -> WidgetVisualContent {
        WidgetVisualContent {
            height: self.inputs_for(id, world).extent(),
            ..WidgetVisualContent::default()
        }
    }

    fn solve_content_parts(
        &self,
        id: StableNodeId,
        world: &UiWorld,
        _bounds: LayoutBox,
        content: LayoutBox,
        _writing: nana_ui_core::WritingContext,
    ) -> Option<crate::layout_engine::parts::ContentParts> {
        Some(progress_parts(content, self.inputs_for(id, world)))
    }

    fn paint(&self, ctx: &WidgetPaintCtx<'_>) -> WidgetPaintOutput {
        let inputs = self.inputs_for(ctx.id, ctx.world);
        let track = progress_track(ctx.content, inputs);
        let corner_radius = (inputs.thickness / 2.0).max(0.0);
        let ratio = self.shown_ratio.clamp(0.0, 1.0);
        let fill = match self.mode {
            ProgressMode::Value => LayoutBox {
                width: track.width * ratio,
                ..track
            },
            ProgressMode::Sweep { phase } => {
                let phase = if phase.is_finite() {
                    phase.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let lead = (1.0 + PROGRESS_SWEEP_SEGMENT) * phase - PROGRESS_SWEEP_SEGMENT;
                let start = lead.clamp(0.0, 1.0);
                let end = (lead + PROGRESS_SWEEP_SEGMENT).clamp(0.0, 1.0);
                LayoutBox {
                    x: track.x + track.width * start,
                    width: track.width * (end - start),
                    ..track
                }
            }
            ProgressMode::Still => track,
        };
        // A known amount can stand clear of what is left of the track.
        let gap = ctx.theme.recipes().progress().gap;
        let rest = if gap > 0.0 && matches!(self.mode, ProgressMode::Value) && fill.width > 0.0 {
            let taken = (fill.width + gap).min(track.width);
            LayoutBox {
                x: track.x + taken,
                width: track.width - taken,
                ..track
            }
        } else {
            track
        };
        let parts = ctx.content_parts();
        let part = |kind| crate::layout_engine::parts::part_bounds(&parts, kind);
        let typography = ctx.theme.typography();
        let fill_role = self.fill.unwrap_or_else(|| {
            ctx.theme
                .recipes()
                .foreground(ComponentRecipeId::Indicator, false)
        });
        let fill_color = match self.mode {
            ProgressMode::Still => SemanticColorMix::alpha(fill_role, PROGRESS_STILL_ALPHA)
                .resolve(ctx.style_model)
                .as_rgba_array(),
            _ => ctx.style_model.color(fill_role).as_rgba_array(),
        };

        let mut out = WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            ..WidgetPaintOutput::new()
        };
        if let Some((label, bounds)) = self.label.as_ref().zip(part(LayoutPartKind::Label)) {
            out.push(
                2,
                WidgetPaintOp::Text(widget_text_region(
                    &ComponentTextRegion {
                        bounds,
                        content: TextValue::from(Arc::clone(label)),
                        color: Some(ctx.style.color_in_authored_space().unwrap_or_else(|| {
                            ctx.style_model
                                .color(SemanticColorRole::Text)
                                .as_rgba_array()
                                .into()
                        })),
                        font_size: typography.meta,
                        font_weight: Some(typography.medium),
                    },
                    TextHorizontalAlignment::Start,
                    true,
                )),
            );
        }
        out.push(
            3,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: rest,
                fill: ctx.background_paint(),
                corner_radius: [corner_radius; 4],
                ..WidgetQuad::default()
            }),
        );
        out.push(
            4,
            WidgetPaintOp::Quad(WidgetQuad {
                rect: fill,
                fill: Some(fill_color.into()),
                corner_radius: [corner_radius; 4],
                ..WidgetQuad::default()
            }),
        );
        if let Some(cancel) = part(LayoutPartKind::TrailingContent) {
            out.push(
                5,
                WidgetPaintOp::Text(widget_text_region(
                    &ComponentTextRegion {
                        bounds: cancel,
                        content: TextValue::from("×"),
                        color: ctx.style.color_in_authored_space(),
                        font_size: ctx.theme.typography().card_title,
                        font_weight: None,
                    },
                    TextHorizontalAlignment::Center,
                    false,
                )),
            );
        }
        out
    }
}

/// Indeterminate loading indicator with an optional muted label.
///
/// Rotation is a Motion IR infinite timeline started on mount. The host does
/// not tick `phase`; samples write the visual. Hide or unmount to stop.
#[derive(Debug, Clone, PartialEq)]
pub struct Spinner {
    pub label: Arc<str>,
    /// Whether the label is painted beside the glyph. A hidden label is still
    /// the spinner's accessible name, for indicators that sit in tight rows.
    pub label_visible: bool,
    pub size: f32,
    /// Runtime-sampled rotation phase in `0.0..=1.0`. The animation dispatch
    /// owns this field, so a mounted spinner turns without the host ticking it.
    pub(crate) phase: f32,
    pub style: NodeStyle,
}

impl Spinner {
    /// Playback longhands of the infinite rotation timeline.
    pub(crate) const SPIN_PLAYBACK: AnimationPlayback = AnimationPlayback {
        iteration_count: AnimationIteration::INFINITE,
        direction: AnimationDirection::Normal,
        fill_mode: AnimationFillMode::None,
        play_state: AnimationPlayState::Running,
        paused_at: None,
    };

    /// The spinner's rotation timeline anchored at `start`, or `None` when its
    /// hashed animation ID would be zero.
    pub(crate) fn spin_animation(
        id: StableNodeId,
        start: Duration,
        duration: Duration,
        easing: Easing,
    ) -> Option<AnimationSpec> {
        let animation = component_animation_id(component_animation_kinds::SPINNER, id)?;
        Some(AnimationSpec::new(
            animation,
            id,
            start,
            duration,
            crate::framework::COMPONENT_FRAME_INTERVAL,
            easing,
        ))
    }

    pub fn new(label: impl Into<Arc<str>>) -> Self {
        Self {
            label: label.into(),
            label_visible: true,
            size: SPINNER_DEFAULT_SIZE,
            phase: 0.0,
            style: NodeStyle::default(),
        }
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = sanitize_spinner_size(size);
        self
    }

    /// Keep the label as the accessible name without painting it.
    pub fn label_visible(mut self, visible: bool) -> Self {
        self.label_visible = visible;
        self
    }

    fn painted_label(&self) -> &str {
        if self.label_visible {
            self.label.as_ref()
        } else {
            ""
        }
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    fn resolved_size(&self) -> f32 {
        sanitize_spinner_size(self.size)
    }

    fn resolved_phase(&self) -> f32 {
        if self.phase.is_finite() {
            self.phase
        } else {
            0.0
        }
    }

    fn effective_style(&self) -> NodeStyle {
        let size = self.resolved_size();
        let mut style = self.style.clone();
        style.set_foreground(Some(SemanticColorRole::Muted));
        style.set_background(None);
        style.set_border(None);
        style.text_vertical_alignment = TextVerticalAlignment::Center;
        let layout = Arc::make_mut(&mut style.layout);
        layout.width = Some(LengthSpec::Shrink);
        layout.min_width = Some(LengthSpec::Px(size));
        layout.height = Some(LengthSpec::Px(size.max(SPINNER_DEFAULT_SIZE)));
        layout.direction = Some(FlexDirection::Row);
        layout.align_items = AlignSpec::Center;
        layout.gap = Some(LengthSpec::Px(SPINNER_GAP));
        layout.theme.gap = Some(crate::theme_intent::space(nana_ui_core::SpacingStep::Sm));
        layout.padding_left = Some(LengthSpec::Px(if self.painted_label().is_empty() {
            0.0
        } else {
            size + SPINNER_GAP
        }));
        layout.theme.padding_left = if self.painted_label().is_empty() {
            None
        } else {
            Some(crate::theme_intent::space(nana_ui_core::SpacingStep::Sm).offset(size))
        };
        // `padding_left` above is the spinner's own glyph lane and stays
        // framework-owned; the other three edges are the caller's.
        for edge in [
            &mut layout.padding_right,
            &mut layout.padding_top,
            &mut layout.padding_bottom,
        ] {
            if edge.is_none() {
                *edge = Some(LengthSpec::Px(0.0));
            }
        }
        layout.border_width = Some(0.0);
        crate::theme_intent::font(layout, nana_ui_core::TypeRole::Meta);
        style
    }
}

impl Spinner {
    /// Visual primitive payload projected per spinner node.
    fn visual(&self) -> SpinnerVisual {
        SpinnerVisual {
            label: Arc::from(self.painted_label()),
            size: self.resolved_size(),
            phase: self.resolved_phase(),
        }
    }
}

/// Visual state for [`Spinner`] and loading [`crate::Thumbnail`] nodes.
#[derive(Debug, Clone, PartialEq)]
pub struct SpinnerVisual {
    pub label: Arc<str>,
    pub size: f32,
    pub phase: f32,
}

impl crate::WidgetVisual for SpinnerVisual {
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn dyn_eq(&self, other: &dyn std::any::Any) -> bool {
        other.downcast_ref::<Self>().is_some_and(|rhs| self == rhs)
    }

    fn theme_dependency_mask(&self) -> nana_ui_core::ThemeDependencyMask {
        nana_ui_core::ThemeDependencyMask::COLOR_ANY
    }

    fn apply_animation_sample(
        &self,
        kind: u64,
        sample: &crate::AnimationSample,
    ) -> Option<crate::WidgetVisualHandle> {
        if kind != crate::component_animation_kinds::SPINNER {
            return None;
        }
        let mut next = self.clone();
        next.phase = sample.progress;
        Some(crate::WidgetVisualHandle::new(next))
    }

    fn paint(&self, ctx: &crate::WidgetPaintCtx<'_>) -> crate::WidgetPaintOutput {
        let extent = self
            .size
            .max(0.0)
            .min(ctx.bounds.width)
            .min(ctx.bounds.height);
        // Unlabeled spinners (Thumbnail loading) sit in the box center.
        // A labeled Spinner keeps the glyph in the leading padding lane so it
        // does not cover the caption.
        let x = if self.label.trim().is_empty() {
            ctx.bounds.x + (ctx.bounds.width - extent) / 2.0
        } else {
            ctx.bounds.x
        };
        let y = ctx.bounds.y + (ctx.bounds.height - extent) / 2.0;
        let role = ctx
            .theme
            .recipes()
            .foreground(nana_ui_core::ComponentRecipeId::Indicator, false);
        let fg = ctx.style_model.color(role).as_rgba_array();
        let phase = (self.phase.clamp(0.0, 1.0) * 8.0).floor() as u8 % 8;
        let mut out = crate::WidgetPaintOutput {
            root_paint: crate::RootSurfacePaint::CssOnly,
            ..crate::WidgetPaintOutput::with_node_text()
        };
        out.push(
            3,
            crate::WidgetPaintOp::Icon(crate::WidgetIcon {
                bounds: crate::LayoutBox {
                    x,
                    y,
                    width: extent,
                    height: extent,
                },
                glyph: crate::WidgetGlyph::Spinner { phase },
                color: Some(fg.into()),
                align_to_adjacent_text: false,
            }),
        );
        out
    }
}

impl ComponentView for Spinner {
    const TYPE_ID: Option<&'static str> = Some(crate::component_descriptors::SPINNER.type_id);

    const BEHAVIOR: crate::TypeBehavior<Self> = crate::TypeBehavior {
        animation_sample: Some(|cx, target, sample, _| {
            cx.update_component(Entity::<Self>::from_stable_id(target), |spinner, _| {
                spinner.phase = sample.progress;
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
            tag: "spinner".into(),
        }
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        // A busy indicator turns on its own: start the timeline once for a
        // freshly created or mounted node and never restart a running one, so
        // repeated projections and per-frame phase writes cannot reset it.
        // A hidden spinner generates no box, so its timeline stops rather than
        // holding the host awake for a turn nobody can see.
        let theme = world.node_theme(id);
        let duration = theme.duration(nana_ui_core::MotionRole::SpinnerRotation);
        let easing = theme.motion().easing(nana_ui_core::EasingRole::Linear);
        if let Some(spec) = Self::spin_animation(id, Duration::ZERO, duration, easing) {
            let startable = !world.contains(id) || world.is_mounted(id);
            let running = world.animation_is_active(spec.id);
            if self.style.layout.hidden {
                if running {
                    mutations.stop_animation(spec.id);
                }
            } else if startable && !running {
                mutations.start_animation_with_playback(spec, Self::SPIN_PLAYBACK);
            }
        }
        let text = self.painted_label();
        if world.text(id) != Some(text) {
            mutations.set_text(
                id,
                TextContent {
                    value: text.to_owned().into(),
                },
            );
        }
        let style = self.effective_style();
        if world.node_style(id) != Some(&style) {
            mutations.set_style(id, style);
        }
        let visual = self.visual();
        if world.widget_visual_as::<SpinnerVisual>(id) != Some(&visual) {
            mutations.set_widget_visual(id, Some(visual));
        }
        let interaction = InteractionState {
            pointer_events: false,
            focusable: false,
        };
        if world.interaction(id) != Some(interaction) {
            mutations.set_interaction(id, interaction);
        }
        project_accessibility(
            id,
            world,
            mutations,
            AccessibilityState {
                role: AccessibilityRole::ProgressIndicator,
                label: Some(Arc::clone(&self.label)),
                busy: true,
                ..AccessibilityState::default()
            },
        );
    }
}

impl UiWorld {
    /// Page-space geometry of a [`EmptyStateVisual`] node, matching extraction.
    pub fn empty_state_geometry(&self, id: StableNodeId) -> Option<EmptyStateGeometry> {
        self.query_visual_geometry::<EmptyStateVisual, _>(id, true, None, false, |visual, _| {
            let bounds = self.component_layout_box(id)?;
            let content = self.component_content_box(id)?;
            let style_model = self.node_style_model(id);
            let secondary = self.secondary_text_color(id);
            Some(visual.geometry_in(id, self, bounds, content, style_model, secondary))
        })
    }

    pub(crate) fn empty_state_text(
        &self,
        id: StableNodeId,
    ) -> Option<&crate::components::EmptyStateTextPresentation> {
        self.nodes().empty_state_text(id)
    }

    pub(crate) fn empty_state_inputs(&self, id: StableNodeId) -> Option<EmptyStateInputs> {
        let EmptyStateVisual {
            icon,
            compact,
            action,
            ..
        } = self.widget_visual_as::<EmptyStateVisual>(id)?;
        let spacing = self.node_theme(id).spacing();
        let gap = if *compact { spacing.xxs } else { spacing.sm };
        Some(EmptyStateInputs {
            icon: icon.map(|_| spacing.page_tight + spacing.xxs),
            gap,
            centred: !*compact,
            action: action.map(|_| spacing.xs),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AppContext, Button, DocumentId, FrameworkError, ProgressCancelled};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use unicode_segmentation::UnicodeSegmentation;

    #[derive(Default)]
    struct WrappingShaper;

    impl crate::TextShaper for WrappingShaper {
        fn shape(
            &mut self,
            _id: StableNodeId,
            text: &crate::TextContent,
            style: &crate::ComputedStyle,
            constraints: crate::TextShapeConstraints,
        ) -> crate::TextMetrics {
            let count = text.value.graphemes(true).count();
            if count == 0 {
                return crate::TextMetrics::default();
            }
            let advance = style.font_size;
            let natural_width = count as f32 * advance;
            let columns = constraints
                .max_width
                .filter(|_| constraints.wrap)
                .map(|width| (width / advance).floor().max(1.0) as usize)
                .unwrap_or(count);
            let lines = count.div_ceil(columns);
            crate::TextMetrics {
                width: constraints
                    .max_width
                    .map_or(natural_width, |width| natural_width.min(width)),
                height: lines as f32 * style.font_size * 1.2,
                ascent: None,
            }
        }
    }

    fn document() -> DocumentId {
        DocumentId::new(1).unwrap()
    }

    fn layout(context: &mut AppContext, id: StableNodeId, width: f32, height: f32) {
        let mut mutations = MutationQueue::new();
        mutations.write_layout(
            id,
            crate::LayoutBox {
                x: 10.0,
                y: 20.0,
                width,
                height,
            },
        );
        context.commit_mutations(mutations).unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
    }

    #[test]
    fn hidden_spinner_label_names_it_without_painting_text() {
        let mut context = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let spinner = context
            .create_component(document, Spinner::new("处理中").label_visible(false))
            .unwrap();
        let id = spinner.stable_id();
        assert_eq!(context.world().text(id), Some(""));
        assert_eq!(
            context
                .world()
                .accessibility(id)
                .and_then(|state| state.label.clone())
                .as_deref(),
            Some("处理中")
        );
    }

    #[test]
    fn status_badge_projects_tone_density_and_accessible_label() {
        let mut context = AppContext::new();
        let badge = context
            .create_component(
                document(),
                StatusBadge::new("Offline", nana_ui_core::StatusTone::Danger).compact(false),
            )
            .unwrap();
        let id = badge.stable_id();

        assert_eq!(context.world().text(id), Some("Offline"));
        assert_eq!(
            context.world().node_style(id).unwrap().foreground_role(),
            Some(SemanticColorRole::Danger)
        );
        assert_eq!(
            context.world().node_style(id).unwrap().layout.font_size,
            Some(nana_ui_core::type_scale::META)
        );
        assert_eq!(
            context.world().accessibility(id).unwrap().label.as_deref(),
            Some("Offline")
        );
        layout(&mut context, id, 96.0, 24.0);
        let badge_paint = |context: &AppContext| {
            let paint = context.world().widget_paint(id).unwrap();
            let background = paint
                .root_surface
                .as_ref()
                .and_then(|surface| surface.background)
                .flatten()
                .expect("status badge background")
                .to_srgb();
            let WidgetPaintOp::Text(label) = &paint
                .ops
                .iter()
                .find(|tagged| tagged.slot == 2)
                .expect("status badge label")
                .op
            else {
                panic!("status badge label");
            };
            let WidgetPaintOp::Quad(dot) = &paint
                .ops
                .iter()
                .find(|tagged| tagged.slot == 3)
                .expect("status badge dot")
                .op
            else {
                panic!("status badge dot");
            };
            (
                dot.rect,
                label.clone(),
                background,
                dot.fill.expect("status badge foreground").to_srgb(),
            )
        };
        let (indicator, label, background, foreground) = badge_paint(&context);
        assert!(indicator.width > 0.0);
        assert_eq!(label.font_size, nana_ui_core::type_scale::META);
        assert_eq!(label.font_weight, Some(nana_ui_core::type_scale::MEDIUM));
        assert_eq!(background[..3], foreground[..3]);
        assert!(background[3] < foreground[3]);
        let dark_foreground = foreground;
        let mut theme = MutationQueue::new();
        theme.set_preset_theme(crate::ThemeAppearance::Light);
        context.commit_mutations(theme).unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let (_, _, _, foreground) = badge_paint(&context);
        assert_ne!(foreground, dark_foreground);
    }

    /// A badge in a document set at a smaller system text size paints its
    /// label at the size it was measured at, so it fits its pill.
    #[test]
    fn status_badge_label_follows_the_documents_text_scale() {
        let mut context = AppContext::new();
        context.set_document_text_scale(document(), Some(0.9));
        let badge = context
            .create_component(
                document(),
                StatusBadge::new("正在使用", nana_ui_core::StatusTone::Neutral),
            )
            .unwrap();
        let id = badge.stable_id();
        layout(&mut context, id, 120.0, 24.0);
        let paint = context.world().widget_paint(id).unwrap();
        let WidgetPaintOp::Text(label) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 2)
            .expect("status badge label")
            .op
        else {
            panic!("status badge label");
        };
        let expected = nana_ui_core::type_scale::HINT * 0.9;
        assert!(
            (label.font_size - expected).abs() < 0.01,
            "{} != {expected}",
            label.font_size
        );
    }

    #[test]
    fn status_dot_projects_tone_circular_radius_and_optional_size() {
        let mut context = AppContext::new();
        let dot = context
            .create_component(
                document(),
                StatusDot::new(nana_ui_core::StatusTone::Success).label(Some("在线".into())),
            )
            .unwrap();
        let id = dot.stable_id();

        let style = context.world().node_style(id).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::Success));
        assert_eq!(
            style.layout.width,
            Some(LengthSpec::Px(nana_ui_core::space::SM))
        );
        assert_eq!(
            style.layout.height,
            Some(LengthSpec::Px(nana_ui_core::space::SM))
        );
        assert_eq!(style.layout.border_radius, Some(nana_ui_core::FULL_RADIUS));
        assert_eq!(
            context.world().accessibility(id).unwrap().label.as_deref(),
            Some("在线")
        );

        let sized = context
            .create_component(
                document(),
                StatusDot::new(nana_ui_core::StatusTone::Warning).size(Some(10.0)),
            )
            .unwrap()
            .stable_id();
        let sized_style = context.world().node_style(sized).unwrap();
        assert_eq!(sized_style.layout.width, Some(LengthSpec::Px(10.0)));
        assert_eq!(sized_style.layout.height, Some(LengthSpec::Px(10.0)));
        assert_eq!(
            sized_style.background_role(),
            Some(SemanticColorRole::Warning)
        );
    }

    #[test]
    fn validation_message_projects_intent_and_invalid_semantics() {
        let mut context = AppContext::new();
        let message = context
            .create_component(
                document(),
                ValidationMessage::new(
                    "A project is required",
                    nana_ui_core::ValidationIntent::Warning,
                ),
            )
            .unwrap();
        let id = message.stable_id();

        assert_eq!(
            context.world().node_style(id).unwrap().foreground_role(),
            Some(SemanticColorRole::Warning)
        );
        let accessibility = context.world().accessibility(id).unwrap();
        assert!(accessibility.invalid);
        assert_eq!(
            accessibility.label.as_deref(),
            Some("A project is required")
        );
        layout(&mut context, id, 180.0, 18.0);
        let paint = context.world().widget_paint(id).unwrap();
        let WidgetPaintOp::Text(label) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 2)
            .expect("validation label")
            .op
        else {
            panic!("validation label");
        };
        let WidgetPaintOp::Quad(dot) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 3)
            .expect("validation dot")
            .op
        else {
            panic!("validation dot");
        };
        let indicator = dot.rect;
        let (foreground, _) = dot.border.expect("validation foreground");
        assert!(indicator.width > 0.0);
        assert_eq!(label.font_size, nana_ui_core::type_scale::HINT);
        assert_eq!(label.color, Some(foreground));
        // The geometry carries the resolved theme weight; the authored style
        // stays unset so a parent or a live theme can supply it.
        assert_eq!(
            label.font_weight,
            Some(context.world().theme().typography().regular)
        );
        assert_eq!(
            context.world().node_style(id).unwrap().layout.font_weight,
            None
        );
    }

    #[test]
    fn empty_state_wrapped_intrinsics_drive_action_layout_and_settle() {
        let mut context = AppContext::new();
        let action = context
            .create_detached_component(document(), Button::new("继续"))
            .unwrap();
        let empty = context
            .create_component(
                document(),
                EmptyState::new("没有可显示的项目👩‍💻请稍后再试")
                    .message("较长的说明文字会根据最终内容宽度自动换行🙂")
                    .icon(Icons::Folder),
            )
            .unwrap();
        context
            .set_empty_state_action(empty, Some(action.stable_id()))
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let mut shaper = WrappingShaper;
        context.shape_text(&work.text, &mut shaper).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(120.0, 400.0))
            .unwrap();
        let first_action_y = context
            .world()
            .component_layout_box(action.stable_id())
            .unwrap()
            .y;

        assert!(
            context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap()
        );
        context
            .layout_document(document(), crate::LayoutViewport::new(120.0, 400.0))
            .unwrap();
        assert!(
            !context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap()
        );

        let crate::EmptyStateGeometry {
            title,
            message: Some(message),
            action: Some(action_bounds),
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("wrapped empty state geometry")
        };
        assert!(title.bounds.height > 13.0 * 1.2);
        assert!(message.bounds.height > 12.0 * 1.2);
        assert!(action_bounds.y > first_action_y);
        assert!((action_bounds.y - (message.bounds.y + message.bounds.height) - 10.0).abs() < 0.01);

        let metrics = (title.bounds.height, message.bounds.height, action_bounds.y);
        context
            .set_preset_theme(crate::ThemeAppearance::Light)
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        assert!(
            !context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap()
        );
        let crate::EmptyStateGeometry {
            title,
            message: Some(message),
            action: Some(action),
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("light empty state geometry")
        };
        assert_eq!(
            metrics,
            (title.bounds.height, message.bounds.height, action.y)
        );
    }

    /// A title or message that wraps keeps every line where its block
    /// stands, not only the longest.
    #[test]
    fn empty_state_wrapped_lines_align_with_their_block() {
        for (compact, expected) in [
            (false, TextHorizontalAlignment::Center),
            (true, TextHorizontalAlignment::Start),
        ] {
            let mut context = AppContext::new();
            let empty = context
                .create_component(
                    document(),
                    EmptyState::new("没有可显示的项目请稍后再试")
                        .message("较长的说明文字会根据最终内容宽度自动换行")
                        .compact(compact),
                )
                .unwrap();
            let work = context.take_system_work();
            context.resolve_styles(&work.style).unwrap();
            let mut shaper = WrappingShaper;
            context.shape_text(&work.text, &mut shaper).unwrap();
            let viewport = crate::LayoutViewport::new(120.0, 400.0);
            context.layout_document(document(), viewport).unwrap();
            context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap();
            context.layout_document(document(), viewport).unwrap();
            let paint = context.world().widget_paint(empty.stable_id()).unwrap();
            let lines: Vec<_> = paint
                .ops
                .iter()
                .filter_map(|tagged| match &tagged.op {
                    WidgetPaintOp::Text(text) => Some((text.wrap, text.horizontal_alignment)),
                    _ => None,
                })
                .collect();
            assert_eq!(lines, [(true, expected); 2], "compact: {compact}");
        }
    }

    #[test]
    fn empty_state_title_only_has_no_synthetic_spacing() {
        let mut context = AppContext::new();
        let empty = context
            .create_component(document(), EmptyState::new("空").compact(true))
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let mut shaper = WrappingShaper;
        context.shape_text(&work.text, &mut shaper).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(100.0, 100.0))
            .unwrap();
        context
            .shape_text_for_layout(document(), &mut shaper)
            .unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(100.0, 100.0))
            .unwrap();
        let crate::EmptyStateGeometry {
            icon: None,
            message: None,
            action: None,
            title,
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("title-only empty state geometry")
        };
        assert_eq!(title.bounds.height, 12.0 * 1.2);
        // The title is laid out inside the padding, before the children
        // (#385): the padding is the compact default alone.
        assert_eq!(
            context
                .world()
                .node_style(empty.stable_id())
                .unwrap()
                .layout
                .padding_top,
            Some(LengthSpec::Px(8.0))
        );
        assert_eq!(
            context
                .world()
                .leading_parts(empty.stable_id())
                .map(|lead| lead.extent),
            Some(title.bounds.height)
        );
    }

    #[test]
    fn normal_empty_state_centers_shaped_regions() {
        let mut context = AppContext::new();
        let empty = context
            .create_component(
                document(),
                EmptyState::new("ABCDE").message("这是用于验证窄宽换行起点的较长消息文本"),
            )
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let mut shaper = WrappingShaper;
        context.shape_text(&work.text, &mut shaper).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(120.0, 200.0))
            .unwrap();
        assert!(
            context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap()
        );
        context
            .layout_document(document(), crate::LayoutViewport::new(120.0, 200.0))
            .unwrap();

        let crate::EmptyStateGeometry {
            content_clip: clip,
            title,
            message: Some(message),
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("normal empty state geometry")
        };
        assert!(message.bounds.height > 12.0 * 1.2);
        assert!(title.bounds.width < message.bounds.width);
        assert!(title.bounds.x > message.bounds.x);
        assert!((title.bounds.x - (clip.x + (clip.width - title.bounds.width) / 2.0)).abs() < 0.01);
        assert!(
            (message.bounds.x - (clip.x + (clip.width - message.bounds.width) / 2.0)).abs() < 0.01
        );
    }

    #[test]
    fn extremely_narrow_empty_state_keeps_intrinsics_ordered_inside_content_width() {
        let mut context = AppContext::new();
        let action = context
            .create_detached_component(document(), Button::new("Action"))
            .unwrap();
        let empty = context
            .create_component(
                document(),
                EmptyState::new("标题")
                    .icon(Icons::Folder)
                    .message("包含 emoji 🎉 的窄宽消息"),
            )
            .unwrap();
        context
            .set_empty_state_action(empty, Some(action.stable_id()))
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let mut shaper = WrappingShaper;
        context.shape_text(&work.text, &mut shaper).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(40.0, 400.0))
            .unwrap();
        assert!(
            context
                .shape_text_for_layout(document(), &mut shaper)
                .unwrap()
        );
        context
            .layout_document(document(), crate::LayoutViewport::new(40.0, 400.0))
            .unwrap();

        let crate::EmptyStateGeometry {
            content_clip: clip,
            icon: Some((_, icon, _)),
            title,
            message: Some(message),
            action: Some(action),
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("narrow empty state geometry")
        };
        for bounds in [icon, title.bounds, message.bounds] {
            assert!(bounds.x >= clip.x);
            assert!(bounds.x + bounds.width <= clip.x + clip.width + 0.01);
        }
        assert!(icon.y + icon.height <= title.bounds.y + 0.01);
        assert!(title.bounds.y + title.bounds.height <= message.bounds.y + 0.01);
        assert!(message.bounds.y + message.bounds.height <= action.y + 0.01);
    }

    #[test]
    fn empty_state_root_clip_bounds_action_hit_testing_and_accessibility() {
        let mut context = AppContext::new();
        let action = context
            .create_detached_component(document(), Button::new("Action"))
            .unwrap();
        let empty = context
            .create_component(document(), EmptyState::new("Empty"))
            .unwrap();
        context
            .set_empty_state_action(empty, Some(action.stable_id()))
            .unwrap();
        let mut layouts = MutationQueue::new();
        layouts.write_layout(
            empty.stable_id(),
            crate::LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 50.0,
            },
        );
        layouts.write_layout(
            action.stable_id(),
            crate::LayoutBox {
                x: 80.0,
                y: 40.0,
                width: 40.0,
                height: 20.0,
            },
        );
        context.commit_mutations(layouts).unwrap();
        context.rebuild_hit_test(document());

        assert_eq!(
            context.world().hit_test(document(), 95.0, 45.0),
            Some(action.stable_id())
        );
        assert_ne!(
            context.world().hit_test(document(), 110.0, 45.0),
            Some(action.stable_id())
        );
        let action_accessibility = context
            .world()
            .project_accessibility(document())
            .into_iter()
            .find(|node| node.id == action.stable_id())
            .unwrap();
        assert_eq!(
            action_accessibility.bounds,
            crate::LayoutBox {
                x: 80.0,
                y: 40.0,
                width: 20.0,
                height: 10.0,
            }
        );

        let mut outside = MutationQueue::new();
        outside.write_layout(
            action.stable_id(),
            crate::LayoutBox {
                x: 110.0,
                y: 40.0,
                width: 20.0,
                height: 10.0,
            },
        );
        context.commit_mutations(outside).unwrap();
        context.rebuild_hit_test(document());
        assert_ne!(
            context.world().hit_test(document(), 115.0, 45.0),
            Some(action.stable_id())
        );
        let accessibility = context.world().project_accessibility(document());
        assert!(
            accessibility
                .iter()
                .all(|node| node.id != action.stable_id())
        );
        assert!(
            accessibility
                .iter()
                .find(|node| node.id == empty.stable_id())
                .unwrap()
                .children
                .is_empty()
        );
    }

    #[test]
    fn compact_empty_state_action_gap_combines_column_and_action_padding() {
        let mut context = AppContext::new();
        let action = context
            .create_detached_component(document(), Button::new("Action"))
            .unwrap();
        let empty = context
            .create_component(
                document(),
                EmptyState::new("Title").message("Message").compact(true),
            )
            .unwrap();
        context
            .set_empty_state_action(empty, Some(action.stable_id()))
            .unwrap();
        let work = context.take_system_work();
        context.resolve_styles(&work.style).unwrap();
        let mut shaper = WrappingShaper;
        context.shape_text(&work.text, &mut shaper).unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(160.0, 120.0))
            .unwrap();
        context
            .shape_text_for_layout(document(), &mut shaper)
            .unwrap();
        context
            .layout_document(document(), crate::LayoutViewport::new(160.0, 120.0))
            .unwrap();
        let crate::EmptyStateGeometry {
            message: Some(message),
            action: Some(action),
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap()
        else {
            panic!("compact action geometry")
        };
        assert!((action.y - (message.bounds.y + message.bounds.height) - 6.0).abs() < 0.01);
    }

    #[test]
    fn empty_state_owns_semantic_content_and_action_mount_is_atomic() {
        let mut context = AppContext::new();
        let action = context
            .create_detached_component(document(), Button::new("Create project").loading(true))
            .unwrap();
        let replacement = context
            .create_detached_component(document(), Button::new("Import project"))
            .unwrap();
        let empty = context
            .create_component(
                document(),
                EmptyState::new("No projects")
                    .icon(Icons::Folder)
                    .message("Create the first project"),
            )
            .unwrap();
        assert_eq!(
            context.world().mount_state(action.stable_id()),
            Some(crate::MountState::Parked)
        );
        assert!(
            !context
                .world()
                .document_order(document())
                .contains(&action.stable_id())
        );
        assert_eq!(context.next_animation_deadline(), None);
        assert_eq!(
            context.world().interaction(empty.stable_id()),
            Some(InteractionState {
                pointer_events: false,
                focusable: false,
            })
        );
        let Some(EmptyStateVisual {
            icon,
            message,
            action: None,
            ..
        }) = context
            .world()
            .widget_visual_as::<EmptyStateVisual>(empty.stable_id())
            .cloned()
        else {
            panic!("empty state visual");
        };
        assert_eq!(icon, Some(Icons::Folder));
        assert_eq!(message.as_deref(), Some("Create the first project"));
        assert!(
            context
                .set_empty_state_action(empty, Some(action.stable_id()))
                .unwrap()
        );
        assert!(
            !context
                .set_empty_state_action(empty, Some(action.stable_id()))
                .unwrap()
        );
        assert_eq!(
            context.world().node(empty.stable_id()).unwrap().children,
            vec![action.stable_id()]
        );
        assert_eq!(context.next_animation_deadline(), Some(Duration::ZERO));

        let missing = StableNodeId::new(999).unwrap();
        assert!(matches!(
            context.set_empty_state_action(empty, Some(missing)),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot)
            }) if parent == empty.stable_id() && slot == missing
        ));
        assert_eq!(
            context.world().node(empty.stable_id()).unwrap().children,
            vec![action.stable_id()]
        );
        assert!(
            context
                .set_empty_state_action(empty, Some(replacement.stable_id()))
                .unwrap()
        );
        assert_eq!(
            context.world().node(empty.stable_id()).unwrap().children,
            vec![replacement.stable_id()]
        );
        assert!(
            context
                .world()
                .node(action.stable_id())
                .unwrap()
                .parent
                .is_none()
        );
        assert_eq!(
            context.world().mount_state(action.stable_id()),
            Some(crate::MountState::Parked)
        );
        assert_eq!(context.next_animation_deadline(), None);
        assert!(context.set_empty_state_action(empty, None).unwrap());
        assert!(
            context
                .world()
                .node(empty.stable_id())
                .unwrap()
                .children
                .is_empty()
        );
        assert!(
            context
                .world()
                .node(replacement.stable_id())
                .unwrap()
                .parent
                .is_none()
        );
        assert_eq!(
            context.world().mount_state(replacement.stable_id()),
            Some(crate::MountState::Parked)
        );
        layout(&mut context, empty.stable_id(), 240.0, 120.0);
        let crate::EmptyStateGeometry {
            icon,
            title,
            message,
            action,
            ..
        } = context
            .world()
            .empty_state_geometry(empty.stable_id())
            .unwrap();
        let Some((kind, _, _)) = icon else {
            panic!("empty state icon");
        };
        assert_eq!(kind, Icons::Folder);
        assert_eq!(title.font_size, 13.0);
        assert_eq!(message.unwrap().font_size, 12.0);
        assert!(action.is_none());
    }

    #[test]
    fn labeled_value_action_is_validated_and_remains_application_owned() {
        let mut context = AppContext::new();
        let foreign_action = context
            .create_detached_component(DocumentId::new(2).unwrap(), Button::new("Foreign"))
            .unwrap();
        let action = context
            .create_detached_component(document(), Button::new("Copy"))
            .unwrap();
        let replacement = context
            .create_detached_component(document(), Button::new("Reveal"))
            .unwrap();
        let owner = context
            .create_component(document(), Button::new("Owner"))
            .unwrap();
        let owned_action = context
            .create_detached_component(document(), Button::new("Owned"))
            .unwrap();
        context.append_child(owner, owned_action).unwrap();
        let summary = context
            .create_component(
                document(),
                LabeledValue::new("Revision", "42").emphasis(ValueEmphasis::Normal),
            )
            .unwrap();
        let id = summary.stable_id();

        assert_eq!(
            context.world().interaction(id),
            Some(InteractionState {
                pointer_events: false,
                focusable: false,
            })
        );
        let missing = StableNodeId::new(999).unwrap();
        assert!(matches!(
            context.set_labeled_value_action(summary, Some(missing)),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot)
            }) if parent == id && slot == missing
        ));
        assert!(matches!(
            context.set_labeled_value_action(summary, Some(foreign_action.stable_id())),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot)
            }) if parent == id && slot == foreign_action.stable_id()
        ));
        assert!(matches!(
            context.set_labeled_value_action(summary, Some(owned_action.stable_id())),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot)
            }) if parent == id && slot == owned_action.stable_id()
        ));
        assert_eq!(context.read(summary, |view| view.action).unwrap(), None);
        assert!(context.world().node(id).unwrap().children.is_empty());
        assert_eq!(
            context
                .world()
                .node(owned_action.stable_id())
                .unwrap()
                .parent,
            Some(owner.stable_id())
        );

        let activations = Arc::new(Mutex::new(0));
        let observed = Arc::clone(&activations);
        context
            .on(action, move |_button, _event: &crate::Activate, _cx| {
                *observed.lock().unwrap() += 1;
            })
            .unwrap();
        assert!(
            context
                .set_labeled_value_action(summary, Some(action.stable_id()))
                .unwrap()
        );

        assert_eq!(
            context.world().widget_visual_as::<LabeledValueVisual>(id),
            Some(&LabeledValueVisual {
                label: Arc::from("Revision"),
                value: Arc::from("42"),
                hint: None,
                value_is_path: false,
                measured: false,
                value_role: SemanticColorRole::Text,
                value_weight: 500,
                compact: true,
                action: Some(action.stable_id()),
            })
        );
        assert_eq!(context.world().text(id), Some(""));
        assert_eq!(
            context.world().interaction(id),
            Some(InteractionState {
                pointer_events: false,
                focusable: false,
            })
        );
        assert_eq!(
            context.world().node(id).unwrap().children,
            vec![action.stable_id()]
        );
        assert!(context.activate_button(action).unwrap());
        assert_eq!(*activations.lock().unwrap(), 1);
        assert!(
            context
                .set_labeled_value_action(summary, Some(replacement.stable_id()))
                .unwrap()
        );
        assert_eq!(
            context.world().node(id).unwrap().children,
            vec![replacement.stable_id()]
        );
        assert!(
            context
                .world()
                .node(action.stable_id())
                .unwrap()
                .parent
                .is_none()
        );
        assert_eq!(
            context.world().mount_state(action.stable_id()),
            Some(crate::MountState::Parked)
        );
        assert!(
            context
                .set_labeled_value_action(summary, Some(action.stable_id()))
                .unwrap()
        );
        assert!(context.activate_button(action).unwrap());
        assert_eq!(*activations.lock().unwrap(), 2);
        assert!(context.set_labeled_value_action(summary, None).unwrap());
        assert!(context.world().node(id).unwrap().children.is_empty());
        let removed = context.remove_view(action).unwrap();
        assert_eq!(removed.label, "Copy");
        assert!(!context.world().contains(action.stable_id()));
        layout(&mut context, id, 180.0, 32.0);
        let paint = context.world().widget_paint(id).unwrap();
        let WidgetPaintOp::Text(label) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 2)
            .expect("labeled value label")
            .op
        else {
            panic!("labeled value label")
        };
        let WidgetPaintOp::Text(value) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 3)
            .expect("labeled value value")
            .op
        else {
            panic!("labeled value value")
        };
        assert_eq!(label.font_size, nana_ui_core::type_scale::HINT);
        assert_eq!(value.font_size, nana_ui_core::type_scale::META);
        assert_eq!(value.font_weight, Some(nana_ui_core::type_scale::MEDIUM));
        assert_ne!(label.color, value.color);
        assert!(
            label.bounds.x + label.bounds.width <= value.bounds.x + 0.01,
            "label must sit left of value, got label={:?} value={:?}",
            label.bounds,
            value.bounds
        );
        assert!(
            label.bounds.y < value.bounds.y + value.bounds.height
                && value.bounds.y < label.bounds.y + label.bounds.height,
            "label and value must share one row, got label={:?} value={:?}",
            label.bounds,
            value.bounds
        );
        assert!(
            (value.bounds.x + value.bounds.width - 190.0).abs() < 1.0,
            "value must hug the trailing edge, got {:?}",
            value.bounds
        );
        let accessibility = context.world().accessibility(id).unwrap();
        assert_eq!(accessibility.label.as_deref(), Some("Revision"));
        assert_eq!(accessibility.value.as_deref(), Some("42"));
    }

    /// 与 world.rs `estimated_text_width` 相同的字符分类估算(ASCII≈0.62×字号,其余≈1.0×字号),
    /// world 模块私有,测试侧镜像一份用于推导自然宽度契约。
    fn estimated_width(text: &str, font_size: f32) -> f32 {
        text.chars()
            .map(|ch| {
                if ch.is_ascii() {
                    font_size * 0.62
                } else {
                    font_size
                }
            })
            .sum::<f32>()
            .max(font_size)
    }

    #[test]
    fn labeled_value_geometry_keeps_label_natural_width_under_long_value() {
        let mut context = AppContext::new();
        let summary = context
            .create_component(
                document(),
                LabeledValue::new(
                    "路径",
                    "/Users/someone/Library/Application Support/models/xxx/model.model3.json",
                ),
            )
            .unwrap();
        let id = summary.stable_id();
        layout(&mut context, id, 180.0, 32.0);
        let pair = || {
            let paint = context.world().widget_paint(id).unwrap();
            let WidgetPaintOp::Text(label) = &paint
                .ops
                .iter()
                .find(|tagged| tagged.slot == 2)
                .expect("labeled value label")
                .op
            else {
                panic!("labeled value label")
            };
            let WidgetPaintOp::Text(value) = &paint
                .ops
                .iter()
                .find(|tagged| tagged.slot == 3)
                .expect("labeled value value")
                .op
            else {
                panic!("labeled value value")
            };
            (label.clone(), value.clone())
        };
        let (label, value) = pair();
        let label_natural = estimated_width("路径", label.font_size);
        assert!(
            label.bounds.width + 0.01 >= label_natural,
            "label must keep its natural width, got {:?} (natural {label_natural})",
            label.bounds
        );
        assert!(
            (value.bounds.width - (180.0 - label_natural - 4.0)).abs() < 1.0,
            "overflowing value must take the remaining width so only the excess becomes an \
             ellipsis, got {:?}",
            value.bounds
        );
        assert!(
            (value.bounds.x + value.bounds.width - 190.0).abs() < 1.0,
            "value must hug the trailing edge, got {:?}",
            value.bounds
        );
        assert!(
            label.bounds.x + label.bounds.width <= value.bounds.x + 0.01,
            "label must not overlap value, got label={:?} value={:?}",
            label.bounds,
            value.bounds
        );
    }

    #[test]
    fn labeled_value_geometry_keeps_regions_disjoint_when_both_sides_overflow() {
        let mut context = AppContext::new();
        let summary = context
            .create_component(
                document(),
                LabeledValue::new(
                    "网络请求失败后的重试策略与指数退避间隔说明",
                    "https://example.com/very/long/path/that/overflows/the/row/index.html",
                ),
            )
            .unwrap();
        let id = summary.stable_id();
        layout(&mut context, id, 180.0, 32.0);
        let paint = context.world().widget_paint(id).unwrap();
        let WidgetPaintOp::Text(label) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 2)
            .expect("labeled value label")
            .op
        else {
            panic!("labeled value label")
        };
        let WidgetPaintOp::Text(value) = &paint
            .ops
            .iter()
            .find(|tagged| tagged.slot == 3)
            .expect("labeled value value")
            .op
        else {
            panic!("labeled value value")
        };
        assert!(
            label.bounds.width >= 0.0 && value.bounds.width >= 0.0,
            "region widths must be non-negative, got label={:?} value={:?}",
            label.bounds,
            value.bounds
        );
        assert!(
            label.bounds.x + label.bounds.width <= value.bounds.x + 0.01,
            "regions must not overlap, got label={:?} value={:?}",
            label.bounds,
            value.bounds
        );
        assert!(
            value.bounds.width + 0.01 >= estimated_width("xx", value.font_size),
            "value must keep a minimal visible width, got {:?}",
            value.bounds
        );
        assert!(
            (value.bounds.x + value.bounds.width - 190.0).abs() < 1.0,
            "value must hug the trailing edge, got {:?}",
            value.bounds
        );
    }

    #[test]
    fn feedback_helpers_never_park_unowned_field_only_actions() {
        let mut context = AppContext::new();
        let foreign = context
            .create_detached_component(DocumentId::new(2).unwrap(), Button::new("Foreign"))
            .unwrap();
        let empty = context
            .create_component(document(), EmptyState::new("Empty"))
            .unwrap();
        context
            .update_component(empty, |empty, _cx| {
                empty.action = Some(foreign.stable_id());
            })
            .unwrap();
        assert!(matches!(
            context.set_empty_state_action(empty, None),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot),
            }) if parent == empty.stable_id() && slot == foreign.stable_id()
        ));
        assert_eq!(
            context.read(empty, |empty| empty.action).unwrap(),
            Some(foreign.stable_id())
        );
        assert_eq!(
            context.world().mount_state(foreign.stable_id()),
            Some(crate::MountState::Parked)
        );

        let missing = StableNodeId::new(999).unwrap();
        context
            .update_component(empty, |empty, _cx| empty.action = Some(missing))
            .unwrap();
        assert!(matches!(
            context.set_empty_state_action(empty, None),
            Err(FrameworkError::InvalidFeedbackSlots {
                slot: Some(slot),
                ..
            }) if slot == missing
        ));

        let stale = context
            .create_detached_component(document(), Button::new("Stale"))
            .unwrap();
        context
            .update_component(empty, |empty, _cx| {
                empty.action = Some(stale.stable_id());
            })
            .unwrap();
        assert!(context.set_empty_state_action(empty, None).is_err());
        assert_eq!(
            context.world().mount_state(stale.stable_id()),
            Some(crate::MountState::Parked)
        );

        let declared = context
            .create_detached_component(document(), Button::new("Declared"))
            .unwrap();
        let declared_empty = context
            .create_component(
                document(),
                EmptyState::new("Declared empty").action_child(declared.stable_id()),
            )
            .unwrap();
        assert!(
            context
                .set_empty_state_action(declared_empty, Some(declared.stable_id()))
                .unwrap()
        );
        assert_eq!(
            context.world().node(declared.stable_id()).unwrap().parent,
            Some(declared_empty.stable_id())
        );

        let owner = context
            .create_component(document(), Button::new("Owner"))
            .unwrap();
        let owned = context
            .create_detached_component(document(), Button::new("Owned"))
            .unwrap();
        context.append_child(owner, owned).unwrap();
        let summary = context
            .create_component(document(), LabeledValue::new("Key", "Value"))
            .unwrap();
        context
            .update_component(summary, |summary, _cx| {
                summary.action = Some(owned.stable_id());
            })
            .unwrap();
        assert!(matches!(
            context.set_labeled_value_action(summary, None),
            Err(FrameworkError::InvalidFeedbackSlots {
                parent,
                slot: Some(slot),
            }) if parent == summary.stable_id() && slot == owned.stable_id()
        ));
        assert_eq!(
            context.world().node(owned.stable_id()).unwrap().parent,
            Some(owner.stable_id())
        );
        assert_eq!(
            context.world().mount_state(owned.stable_id()),
            Some(crate::MountState::Mounted)
        );
        assert!(
            context
                .world()
                .node(summary.stable_id())
                .unwrap()
                .children
                .is_empty()
        );
    }

    fn progress_ratio(context: &AppContext, id: StableNodeId) -> f32 {
        match context.world().widget_visual_as::<ProgressVisual>(id) {
            Some(visual) => visual.value_ratio,
            other => panic!("progress visual: {other:?}"),
        }
    }

    fn progress_fill_width(context: &AppContext, id: StableNodeId) -> (f32, f32) {
        let paint = context.world().widget_paint(id).expect("progress paint");
        let track = match &paint.ops.iter().find(|op| op.slot == 3).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad.rect,
            other => panic!("progress track: {other:?}"),
        };
        let fill = match &paint.ops.iter().find(|op| op.slot == 4).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad.rect,
            other => panic!("progress fill: {other:?}"),
        };
        (track.width, fill.width)
    }

    #[test]
    fn progress_clamps_value_and_fill_width() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(-5.0, 100.0))
            .unwrap();
        let id = progress.stable_id();
        assert_eq!(progress_ratio(&context, id), 0.0);
        assert!(Progress::new(1.0, 0.0).max > 0.0);
        assert!(Progress::new(1.0, f64::NAN).max.is_finite());
        assert!(Progress::new(1.0, f64::INFINITY).max.is_finite());

        context
            .update_component(progress, |progress, _| {
                progress.value = 50.0;
            })
            .unwrap();
        assert_eq!(progress_ratio(&context, id), 0.5);
        layout(&mut context, id, 100.0, 6.0);
        let (track, fill) = progress_fill_width(&context, id);
        assert_eq!(track, 100.0);
        assert!((fill - 50.0).abs() < 0.01);

        context
            .update_component(progress, |progress, _| {
                progress.value = 0.0;
            })
            .unwrap();
        layout(&mut context, id, 100.0, 6.0);
        let (_, fill) = progress_fill_width(&context, id);
        assert_eq!(fill, 0.0);

        context
            .update_component(progress, |progress, _| {
                progress.value = 125.0;
            })
            .unwrap();
        assert_eq!(progress_ratio(&context, id), 1.0);
        layout(&mut context, id, 100.0, 6.0);
        let (track, fill) = progress_fill_width(&context, id);
        assert_eq!(fill, track);
    }

    #[test]
    fn progress_cancellable_reserves_cancel_hit_target() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(
                document(),
                Progress::new(40.0, 100.0)
                    .label("Copying")
                    .cancellable(true),
            )
            .unwrap();
        let id = progress.stable_id();
        layout(&mut context, id, 160.0, 36.0);
        let paint = context
            .world()
            .widget_paint(id)
            .expect("cancellable progress paint");
        let label = match &paint.ops.iter().find(|op| op.slot == 2).unwrap().op {
            crate::WidgetPaintOp::Text(text) => text,
            other => panic!("progress label: {other:?}"),
        };
        let cancel = match &paint.ops.iter().find(|op| op.slot == 5).unwrap().op {
            crate::WidgetPaintOp::Text(text) => text.bounds,
            other => panic!("progress cancel: {other:?}"),
        };
        assert!(cancel.width > 0.0);
        assert!(label.bounds.width < 160.0);
        assert!(context.world().interaction(id).unwrap().pointer_events);

        let cancelled = Arc::new(Mutex::new(false));
        let flag = Arc::clone(&cancelled);
        context
            .on(
                progress,
                move |_progress, _event: &ProgressCancelled, _cx| {
                    *flag.lock().unwrap() = true;
                },
            )
            .unwrap();
        assert!(context.cancel_progress(progress).unwrap());
        assert!(*cancelled.lock().unwrap());
    }

    #[test]
    fn progress_idle_project_does_not_dirty() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(40.0, 100.0).label("Copying"))
            .unwrap();
        let _ = context.take_system_work();
        context.reproject_component(progress).unwrap();
        assert!(context.take_system_work().is_empty());
        let accessibility = context.world().accessibility(progress.stable_id()).unwrap();
        assert_eq!(accessibility.role, AccessibilityRole::ProgressIndicator);
        assert_eq!(accessibility.value.as_deref(), Some("40%"));
        assert_eq!(accessibility.label.as_deref(), Some("Copying"));
    }

    /// A bar fills its row; a style that says how wide it is wins, so a bar
    /// stretched across a column does not widen what sizes to its content.
    #[test]
    fn a_progress_bar_fills_its_row_unless_its_style_gives_a_width() {
        let mut context = AppContext::new();
        let width = |context: &AppContext, id: StableNodeId| {
            context.world().node_style(id).unwrap().layout.width
        };
        let filling = context
            .create_component(document(), Progress::new(1.0, 2.0))
            .unwrap();
        assert_eq!(width(&context, filling.stable_id()), Some(LengthSpec::Fill));
        let mut sized = Progress::new(1.0, 2.0);
        Arc::make_mut(&mut sized.style.layout).width = Some(LengthSpec::Px(120.0));
        let sized = context.create_component(document(), sized).unwrap();
        assert_eq!(
            width(&context, sized.stable_id()),
            Some(LengthSpec::Px(120.0))
        );
    }

    #[test]
    fn spinner_projects_visual_and_label() {
        let mut context = AppContext::new();
        let spinner = context
            .create_component(document(), Spinner::new("Loading"))
            .unwrap();
        let id = spinner.stable_id();
        assert_eq!(context.world().text(id), Some("Loading"));
        match context.world().widget_visual_as::<SpinnerVisual>(id) {
            Some(SpinnerVisual { label, size, phase }) => {
                assert_eq!(&**label, "Loading");
                assert_eq!(*size, 14.0);
                assert_eq!(*phase, 0.0);
            }
            None => panic!("spinner visual missing"),
        }
        let accessibility = context.world().accessibility(id).unwrap();
        assert_eq!(accessibility.role, AccessibilityRole::ProgressIndicator);
        assert!(accessibility.busy);
        assert_eq!(accessibility.label.as_deref(), Some("Loading"));
        assert_eq!(
            context.world().node_style(id).unwrap().foreground_role(),
            Some(SemanticColorRole::Muted)
        );
        assert_eq!(
            context.world().node_style(id).unwrap().layout.height,
            Some(LengthSpec::Px(14.0))
        );
    }

    #[test]
    fn a_mounted_spinner_turns_without_the_host_ticking_it() {
        fn projected_phase(context: &AppContext, id: StableNodeId) -> f32 {
            match context.world().widget_visual_as::<SpinnerVisual>(id) {
                Some(SpinnerVisual { phase, .. }) => *phase,
                None => panic!("expected a spinner visual"),
            }
        }

        let mut context = AppContext::new();
        let spinner = context
            .create_component(document(), Spinner::new("Loading"))
            .unwrap();
        let id = spinner.stable_id();
        let _ = context.take_system_work();

        let steady = context.advance_animations(Duration::ZERO);
        assert!(steady.has_updates());
        assert_eq!(projected_phase(&context, id), 0.0);
        assert!(
            steady
                .next_deadline
                .is_some_and(|deadline| deadline > Duration::ZERO),
            "the timeline schedules its own follow-up frames"
        );

        context.advance_animations(Duration::from_millis(450));
        let half = projected_phase(&context, id);
        assert!((half - 0.5).abs() < 1e-4, "half a turn at half the period");
        assert!(!context.take_system_work().is_empty());

        context.advance_animations(Duration::from_millis(675));
        assert!(projected_phase(&context, id) > half, "the turn continues");
        assert!(
            context.next_animation_deadline().is_some(),
            "an indeterminate spinner never settles"
        );

        // A hidden spinner must not hold the host awake for an invisible turn.
        context
            .update_component(spinner, |spinner, _| {
                Arc::make_mut(&mut spinner.style.layout).hidden = true;
            })
            .unwrap();
        assert_eq!(context.next_animation_deadline(), None);
        context
            .update_component(spinner, |spinner, _| {
                Arc::make_mut(&mut spinner.style.layout).hidden = false;
            })
            .unwrap();
        assert!(
            context.next_animation_deadline().is_some(),
            "showing it again resumes the turn"
        );
    }

    fn progress_boxes(
        context: &AppContext,
        id: StableNodeId,
    ) -> (crate::LayoutBox, crate::LayoutBox) {
        let paint = context.world().widget_paint(id).expect("progress paint");
        let track = match &paint.ops.iter().find(|op| op.slot == 3).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad.rect,
            other => panic!("progress track: {other:?}"),
        };
        let fill = match &paint.ops.iter().find(|op| op.slot == 4).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad.rect,
            other => panic!("progress fill: {other:?}"),
        };
        (track, fill)
    }

    fn progress_mode(context: &AppContext, id: StableNodeId) -> ProgressMode {
        match context.world().widget_visual_as::<ProgressVisual>(id) {
            Some(visual) => visual.mode,
            other => panic!("progress visual: {other:?}"),
        }
    }

    /// A bar may name its own rail: the track is the node's surface, the
    /// fill the visual's colour, and the box is as tall as the thickness.
    /// Without them it is the bar it always was.
    #[test]
    fn a_progress_bar_takes_its_own_thickness_track_and_fill() {
        let palette = nana_ui_core::SemanticPalette::dark();
        let mut context = AppContext::new();
        let progress = context
            .create_component(
                document(),
                Progress::new(25.0, 100.0)
                    .thickness(3.0)
                    .track(SemanticColorRole::BorderSoft)
                    .fill(SemanticColorRole::Warning),
            )
            .unwrap();
        let id = progress.stable_id();
        let style = context.world().node_style(id).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::BorderSoft));
        // Measure, not the style, makes it as tall as the thickness (#384).
        assert_eq!(style.layout.height, None);
        let extent = |context: &AppContext, id| {
            context
                .world()
                .widget_visual_as::<ProgressVisual>(id)
                .unwrap()
                .inputs(context.world())
                .extent()
        };
        assert_eq!(extent(&context, id), 3.0);
        layout(&mut context, id, 100.0, 3.0);
        let paint = context.world().widget_paint(id).unwrap();
        let (track, corner_radius) = match &paint.ops.iter().find(|op| op.slot == 3).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => (quad.rect, quad.corner_radius[0]),
            other => panic!("progress track: {other:?}"),
        };
        let fill = match &paint.ops.iter().find(|op| op.slot == 4).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad,
            other => panic!("progress fill: {other:?}"),
        };
        assert_eq!(track.height, 3.0);
        assert_eq!(corner_radius, 1.5, "still a pill");
        assert!((fill.rect.width - 25.0).abs() < 0.01);
        assert_eq!(fill.fill, Some(palette.warning.as_rgba_array().into()));

        context
            .update_component(progress, |progress, _| {
                progress.thickness = Some(f32::NAN);
            })
            .unwrap();
        assert_eq!(
            extent(&context, id),
            PROGRESS_GIRTH,
            "a thickness that is not a positive number keeps the rail"
        );

        let plain = context
            .create_component(document(), Progress::new(25.0, 100.0))
            .unwrap();
        let plain_id = plain.stable_id();
        let style = context.world().node_style(plain_id).unwrap();
        assert_eq!(style.background_role(), Some(SemanticColorRole::Subtle));
        assert_eq!(style.layout.height, None);
        assert_eq!(extent(&context, plain_id), 6.0);
        layout(&mut context, plain_id, 100.0, 6.0);
        let plain_paint = context.world().widget_paint(plain_id).unwrap();
        let plain_fill = match &plain_paint.ops.iter().find(|op| op.slot == 4).unwrap().op {
            crate::WidgetPaintOp::Quad(quad) => quad.fill,
            other => panic!("progress fill: {other:?}"),
        };
        assert_eq!(plain_fill, Some(palette.accent.as_rgba_array().into()));
    }

    /// An indeterminate bar has no amount to report: assistive technology
    /// hears a busy progress indicator with no value. Made determinate, it
    /// reports its percentage again.
    #[test]
    fn an_indeterminate_bar_is_busy_and_reports_no_amount() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(
                document(),
                Progress::new(40.0, 100.0)
                    .label("Exporting")
                    .indeterminate(true),
            )
            .unwrap();
        let id = progress.stable_id();
        let accessibility = context.world().accessibility(id).unwrap();
        assert_eq!(accessibility.role, AccessibilityRole::ProgressIndicator);
        assert!(accessibility.busy);
        assert_eq!(accessibility.label.as_deref(), Some("Exporting"));
        assert_eq!(accessibility.value, None);
        assert_eq!(
            (
                accessibility.numeric_minimum,
                accessibility.numeric_maximum,
                accessibility.numeric_value
            ),
            (None, None, None)
        );

        context
            .update_component(progress, |progress, _| progress.indeterminate = false)
            .unwrap();
        let accessibility = context.world().accessibility(id).unwrap();
        assert!(!accessibility.busy);
        assert_eq!(accessibility.value.as_deref(), Some("40%"));
        assert_eq!(accessibility.numeric_maximum, Some(100.0));
        assert_eq!(accessibility.numeric_value, Some(40.0));
    }

    #[test]
    fn a_progress_gap_parts_the_fill_from_what_is_left() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(0.25, 1.0))
            .unwrap();
        let id = progress.stable_id();
        layout(&mut context, id, 200.0, 6.0);
        let (track, _) = progress_boxes(&context, id);
        assert_eq!(track.width, 200.0, "no gap: the fill lies over the track");
        context
            .set_theme_definition(
                &nana_ui_core::ThemeDefinition::NANA_DARK
                    .with_progress(nana_ui_core::ProgressRecipe { gap: 2.0 }),
            )
            .unwrap();
        for (value, fill_width, rest_width) in
            [(0.25, 50.0, 148.0), (0.0, 0.0, 200.0), (1.0, 200.0, 0.0)]
        {
            context
                .update_component(progress, |progress, _| progress.value = value)
                .unwrap();
            layout(&mut context, id, 200.0, 6.0);
            let (rest, fill) = progress_boxes(&context, id);
            assert!((fill.width - fill_width).abs() < 0.01, "{value}: {fill:?}");
            assert!((rest.width - rest_width).abs() < 0.01, "{value}: {rest:?}");
            assert!((rest.x + rest.width - track.x - 200.0).abs() < 0.01);
        }
    }

    /// The sweep is a loop the bar starts itself: its segment comes in at
    /// the start of the track and goes out past the end over one pass, and
    /// a projection carries the pass on. Reduced motion stops the loop and
    /// holds a faint fill across the whole track; letting motion back starts
    /// it again, and a determinate bar stops it for good.
    #[test]
    fn an_indeterminate_bar_sweeps_until_motion_is_reduced() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(0.0, 1.0).indeterminate(true))
            .unwrap();
        let id = progress.stable_id();
        let pass = context
            .world()
            .node_theme(id)
            .duration(nana_ui_core::MotionRole::SkeletonPulse);
        let easing = context
            .world()
            .node_theme(id)
            .motion()
            .easing(nana_ui_core::EasingRole::Linear);
        let sweep = Progress::sweep_animation(id, Duration::ZERO, pass, easing)
            .unwrap()
            .id;
        assert!(context.world().animation_is_active(sweep));
        assert_eq!(
            progress_mode(&context, id),
            ProgressMode::Sweep { phase: 0.0 }
        );

        context.advance_animations(Duration::ZERO);
        context.advance_animations(pass / 2);
        let ProgressMode::Sweep { phase } = progress_mode(&context, id) else {
            panic!("a sweeping bar");
        };
        assert!((phase - 0.5).abs() < 1e-3, "half a pass at half the period");
        layout(&mut context, id, 200.0, 6.0);
        let (track, fill) = progress_boxes(&context, id);
        assert!(
            (fill.width - 70.0).abs() < 0.01 && (fill.x - (track.x + 65.0)).abs() < 0.01,
            "half way, a segment 35% of the track sits in its middle: {fill:?}"
        );
        context.reproject_component(progress).unwrap();
        assert_eq!(progress_mode(&context, id), ProgressMode::Sweep { phase });
        assert!(
            context.next_animation_deadline().is_some(),
            "an indeterminate bar never settles"
        );

        context.set_reduced_motion(true);
        assert!(!context.world().animation_is_active(sweep));
        assert_eq!(progress_mode(&context, id), ProgressMode::Still);
        let (track, fill) = progress_boxes(&context, id);
        assert_eq!(fill, track, "a still bar fills the whole track");
        let accent = nana_ui_core::SemanticPalette::dark().accent;
        let still = context
            .world()
            .widget_paint(id)
            .and_then(|paint| {
                paint.ops.iter().find_map(|op| {
                    (op.slot == 4).then_some(&op.op).and_then(|op| match op {
                        crate::WidgetPaintOp::Quad(quad) => {
                            quad.fill.map(nana_ui_core::PaintColor::to_srgb)
                        }
                        _ => None,
                    })
                })
            })
            .unwrap();
        assert!(
            still
                .iter()
                .zip(accent.as_rgba_array())
                .take(3)
                .all(|(still, accent)| (still - accent).abs() < 1e-4),
            "the fill's own hue: {still:?}"
        );
        assert!(
            (still[3] - accent.a * PROGRESS_STILL_ALPHA).abs() < 1e-3,
            "too faint to read as done: {still:?}"
        );
        assert_eq!(context.next_animation_deadline(), None);

        context.set_reduced_motion(false);
        assert!(context.world().animation_is_active(sweep));
        assert!(matches!(
            progress_mode(&context, id),
            ProgressMode::Sweep { .. }
        ));

        context
            .update_component(progress, |progress, _| progress.indeterminate = false)
            .unwrap();
        assert!(!context.world().animation_is_active(sweep));
        assert_eq!(progress_mode(&context, id), ProgressMode::Value);
    }

    #[test]
    fn a_bar_with_value_motion_travels_to_a_new_value_and_can_be_redirected() {
        let mut context = AppContext::new();
        let role = nana_ui_core::MotionRole::MenuPop;
        let progress = context
            .create_component(document(), Progress::new(0.2, 1.0).value_motion(role))
            .unwrap();
        let id = progress.stable_id();
        layout(&mut context, id, 100.0, 6.0);
        let width = |context: &AppContext| progress_boxes(context, id).1.width;
        let write = |context: &mut AppContext, value: f64| {
            context
                .update_component(progress, |progress, _| progress.value = value)
                .unwrap();
        };
        assert!((width(&context) - 20.0).abs() < 0.01, "it starts there");
        assert_eq!(context.next_animation_deadline(), None);

        let pass = context.world().node_theme(id).duration(role);
        write(&mut context, 0.8);
        assert!((width(&context) - 20.0).abs() < 0.01);
        assert_eq!(
            context.world().accessibility(id).unwrap().numeric_value,
            Some(0.8),
            "assistive technology hears the value, not the travel"
        );
        context.advance_animations(pass / 2);
        let half = width(&context);
        assert!(half > 20.0 && half < 80.0, "{half}");
        // Redirected from where it is drawn, with no jump.
        write(&mut context, 0.1);
        assert!((width(&context) - half).abs() < 0.01);
        context.advance_animations(pass * 2);
        assert!((width(&context) - 10.0).abs() < 0.01);
        assert_eq!(context.next_animation_deadline(), None);

        // Reduced motion ends the travel under way and starts none.
        write(&mut context, 0.9);
        context.advance_animations(pass * 2 + pass / 2);
        context.set_reduced_motion(true);
        assert!((width(&context) - 90.0).abs() < 0.01);
        write(&mut context, 0.3);
        assert!((width(&context) - 30.0).abs() < 0.01);
        assert_eq!(context.next_animation_deadline(), None);
    }

    #[test]
    fn a_travel_written_back_before_it_moved_ends_where_it_started() {
        let mut context = AppContext::new();
        let role = nana_ui_core::MotionRole::MenuPop;
        let progress = context
            .create_component(document(), Progress::new(0.2, 1.0).value_motion(role))
            .unwrap();
        let id = progress.stable_id();
        let pass = context.world().node_theme(id).duration(role);
        for value in [0.8, 0.2] {
            context
                .update_component(progress, |progress, _| progress.value = value)
                .unwrap();
        }
        for step in 1..=4 {
            context.advance_animations(pass * step);
        }
        assert_eq!(progress_shown(&context, id), 0.2);
        assert_eq!(context.next_animation_deadline(), None);
    }

    fn progress_shown(context: &AppContext, id: StableNodeId) -> f32 {
        context
            .world()
            .widget_visual_as::<ProgressVisual>(id)
            .unwrap()
            .shown_ratio
    }

    /// Only an amount on screen has a place to travel from: hidden, sweeping
    /// or not mounted, the next one shows at once.
    #[test]
    fn a_bar_that_showed_no_amount_starts_at_its_new_one() {
        let role = nana_ui_core::MotionRole::MenuPop;
        type Write = fn(&mut Progress);
        let hide: (Write, Write) = (
            |bar| Arc::make_mut(&mut bar.style.layout).hidden = true,
            |bar| Arc::make_mut(&mut bar.style.layout).hidden = false,
        );
        let sweep: (Write, Write) = (
            |bar| bar.indeterminate = true,
            |bar| bar.indeterminate = false,
        );
        for (away, back) in [hide, sweep] {
            let mut context = AppContext::new();
            let progress = context
                .create_component(document(), Progress::new(0.2, 1.0).value_motion(role))
                .unwrap();
            let id = progress.stable_id();
            context
                .update_component(progress, |bar, _| away(bar))
                .unwrap();
            context
                .update_component(progress, |bar, _| bar.value = 0.8)
                .unwrap();
            context
                .update_component(progress, |bar, _| back(bar))
                .unwrap();
            assert_eq!(progress_shown(&context, id), 0.8);
        }

        // Never mounted, then parked and mounted again.
        let mut context = AppContext::new();
        let host = context
            .create_component(document(), crate::Stack::column(0.0))
            .unwrap();
        let progress = context
            .create_detached_component(document(), Progress::new(0.2, 1.0).value_motion(role))
            .unwrap();
        let id = progress.stable_id();
        for value in [0.8, 0.4] {
            context
                .update_component(progress, |bar, _| bar.value = value)
                .unwrap();
            assert_eq!(context.next_animation_deadline(), None);
            context.append_child(host, progress).unwrap();
            assert_eq!(progress_shown(&context, id), value as f32);
            let mut queue = MutationQueue::new();
            queue.park_subtree(id);
            context.commit_mutations(queue).unwrap();
        }
    }

    #[test]
    fn a_bar_without_value_motion_jumps() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(0.2, 1.0))
            .unwrap();
        layout(&mut context, progress.stable_id(), 100.0, 6.0);
        context
            .update_component(progress, |progress, _| progress.value = 0.8)
            .unwrap();
        assert!((progress_boxes(&context, progress.stable_id()).1.width - 80.0).abs() < 0.01);
        assert_eq!(context.next_animation_deadline(), None);
    }

    /// Parked, a bar's sweep stops with the rest of what the node animates;
    /// mounted again, it sweeps again without the application asking.
    #[test]
    fn a_remounted_indeterminate_bar_sweeps_again() {
        let mut context = AppContext::new();
        let host = context
            .create_component(document(), crate::Stack::column(0.0))
            .unwrap();
        let parent = context
            .create_component(document(), crate::Stack::column(0.0))
            .unwrap();
        let progress = context
            .create_detached_component(document(), Progress::new(0.0, 1.0).indeterminate(true))
            .unwrap();
        context.append_child(parent, progress).unwrap();
        let pass = context
            .world()
            .node_theme(progress.stable_id())
            .duration(nana_ui_core::MotionRole::SkeletonPulse);
        let easing = context
            .world()
            .node_theme(progress.stable_id())
            .motion()
            .easing(nana_ui_core::EasingRole::Linear);
        let sweep = Progress::sweep_animation(progress.stable_id(), Duration::ZERO, pass, easing)
            .unwrap()
            .id;
        assert!(context.world().animation_is_active(sweep));

        let mut park = MutationQueue::new();
        park.park_subtree(parent.stable_id());
        context.commit_mutations(park).unwrap();
        assert!(!context.world().animation_is_active(sweep));

        let mut remount = MutationQueue::new();
        remount.insert(host.stable_id(), parent.stable_id(), None);
        context.commit_mutations(remount).unwrap();
        assert!(context.world().animation_is_active(sweep));
    }

    /// The sweep's segment slides in from the start and out past the end,
    /// cut to the track: nothing shows at either end of a pass.
    #[test]
    fn the_sweep_segment_enters_and_leaves_the_track() {
        let mut context = AppContext::new();
        let progress = context
            .create_component(document(), Progress::new(0.0, 1.0).indeterminate(true))
            .unwrap();
        let id = progress.stable_id();
        layout(&mut context, id, 100.0, 6.0);
        // At a fifth of the pass the segment's lead is 8% short of the
        // start, so 27 of its 35 show.
        for (phase, x, width) in [(0.0, 0.0, 0.0), (0.2, 0.0, 27.0), (1.0, 100.0, 0.0)] {
            let mut sample = MutationQueue::new();
            sample.set_widget_visual(
                id,
                Some(ProgressVisual {
                    value_ratio: 0.0,
                    shown_ratio: 0.0,
                    value_motion: None,
                    label: None,
                    cancellable: false,
                    mode: ProgressMode::Sweep { phase },
                    thickness: PROGRESS_GIRTH,
                    fill: None,
                }),
            );
            context.commit_mutations(sample).unwrap();
            let (track, fill) = progress_boxes(&context, id);
            assert!(
                (fill.x - (track.x + x)).abs() < 0.01 && (fill.width - width).abs() < 0.01,
                "phase {phase}: {fill:?}"
            );
        }
        let mut broken = MutationQueue::new();
        broken.set_widget_visual(
            id,
            Some(ProgressVisual {
                value_ratio: 0.0,
                shown_ratio: 0.0,
                value_motion: None,
                label: None,
                cancellable: false,
                mode: ProgressMode::Sweep { phase: f32::NAN },
                thickness: PROGRESS_GIRTH,
                fill: None,
            }),
        );
        assert!(context.commit_mutations(broken).is_err());
    }

    #[test]
    fn a_reading_is_a_number_its_limit_and_a_short_unit() {
        let parse = |text| {
            super::Reading::parse(text).map(|reading| (reading.whole, reading.tail, reading.unit))
        };
        assert_eq!(parse("59.9 fps"), Some(("59", ".9", "fps")));
        assert_eq!(parse("60 帧/秒"), Some(("60", "", "帧/秒")));
        assert_eq!(parse("-1,204.50 MiB"), Some(("-1,204", ".50", "MiB")));
        assert_eq!(parse("85%"), Some(("85", "", "%")));
        assert_eq!(parse("8001"), Some(("8001", "", "")));
        assert_eq!(parse("60.1 / 60 fps"), Some(("60", ".1 / 60", "fps")));
        assert_eq!(parse("3 / 5"), Some(("3", " / 5", "")));
        for text in [
            "",
            "--",
            "已连接",
            "1 / 2 / 3",
            "3 / --",
            "1920×1080",
            "12:30",
            "10.0.1.2",
            "5.",
            "60 fps · 48 fps",
            "3 个模型正在使用这张贴图",
        ] {
            assert_eq!(parse(text), None, "{text:?}");
        }
    }

    #[test]
    fn measured_values_step_back_from_the_digits_and_share_a_unit_column() {
        let document = crate::DocumentId::new(1).unwrap();
        let mut cx = crate::AppContext::new();
        let mut texts = |value: &str, width: f32| {
            let entity = cx
                .create_component(document, LabeledValue::new("Rate", value).measured(true))
                .unwrap();
            cx.layout_document(document, crate::LayoutViewport::new(width, 120.0))
                .unwrap();
            let id = entity.stable_id();
            assert_eq!(
                cx.world().accessibility(id).unwrap().value.as_deref(),
                Some(value),
                "read out whole"
            );
            let paint = cx.world().widget_paint(id).unwrap();
            let texts: Vec<_> = paint
                .ops
                .iter()
                .filter(|op| op.slot != 2)
                .filter_map(|op| match &op.op {
                    WidgetPaintOp::Text(text) => Some(text.clone()),
                    _ => None,
                })
                .collect();
            cx.remove_view(entity).unwrap();
            texts
        };
        let fps = texts("59.9 fps", 300.0);
        let words: Vec<_> = fps.iter().map(|text| text.content.as_str()).collect();
        assert_eq!(words, ["59", ".9", "fps"]);
        let weights: Vec<_> = fps.iter().map(|text| text.font_weight.unwrap()).collect();
        assert_eq!(weights, [600, 500, 400]);
        assert!(fps[2].font_size < fps[0].font_size);
        assert!(fps.iter().all(|text| text.tabular_nums));

        let ms = texts("16.7 ms", 300.0);
        assert!(
            (ms[2].bounds.x - fps[2].bounds.x).abs() < 0.01,
            "units of different widths start in one column"
        );
        let percent = texts("85%", 300.0);
        let end = |text: &crate::WidgetText| text.bounds.x + text.bounds.width;
        assert_eq!(end(&percent[0]), percent[1].bounds.x, "no space written");
        assert!(
            (end(&percent[0]) - end(&texts("60 fps", 300.0)[0])).abs() < 0.01,
            "digits end in one column"
        );
        assert_eq!(texts("1920×1080", 300.0).len(), 1, "not a reading");
        assert_eq!(texts("59.9 fps", 30.0).len(), 1, "no room for the steps");
    }

    #[test]
    fn labeled_value_hint_projects_description_and_hint_part() {
        let document = crate::DocumentId::new(1).unwrap();
        let mut context = crate::AppContext::new();
        let entity = context
            .create_component(
                document,
                LabeledValue::new("Device", "iPhone 15").hint("Connected over LAN"),
            )
            .unwrap();
        context
            .layout_document(document, crate::LayoutViewport::new(300.0, 120.0))
            .unwrap();
        let id = entity.stable_id();
        let a11y = context.world().accessibility(id).unwrap();
        assert_eq!(a11y.description.as_deref(), Some("Connected over LAN"));
        assert!(
            context
                .world()
                .content_part_box(id, LayoutPartKind::Hint)
                .is_some()
        );
    }
}
