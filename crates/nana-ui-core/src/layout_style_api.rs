//! Consuming builders for every [`LayoutStyle`] / [`PaintStyle`] field.
//!
//! This is the L3 layout API. The CSS engine writes the same fields after parse;
//! they do not invent a second model.

use crate::box_layout::{
    AlignSpec, BackdropFilter, BackfaceVisibility, BackgroundImage, BackgroundImageFit,
    BackgroundPosition, BorderImageSpec, BorderStyle, BoxShadowSpec, BoxSizing, ClipPath,
    ColorFilter, DirSpec, DisplaySpec, FlexDirection, FlexWrap, FontFeatureSetting, GridAutoFlow,
    GridPlacement, GridRepeatAuto, GridTemplateAreas, GridTrack, HitTestBehavior, JustifySpec,
    LayoutStyle, LengthSpec, LineHeightSpec, LogicalEdges, MaskImage, MixBlendMode, OutlineSpec,
    OverflowSpec, OverflowWrapSpec, PaintMat4, PaintStyle, PaintTransform, PointerEventsSpec,
    PositionSpec, TextAlignSpec, TextDecorationLine, TextShadowSpec, TransformBox, TransformOrigin,
    UserSelectSpec, VerticalAlignSpec, VisibilitySpec, WhiteSpaceSpec, WordBreakSpec,
};

use crate::{PhysicalEdge, ThemeExpr, ThemeProperty};

macro_rules! set_opt {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        $(
            #[inline]
            pub fn $name(mut self, value: $ty) -> Self {
                self.$name = Some(value.into());
                self
            }
        )+
    };
    (@in $group:ident { $($name:ident => $field:ident: $ty:ty),+ $(,)? }) => {
        $(
            #[inline]
            pub fn $name(mut self, value: $ty) -> Self {
                let v = Some(value.into());
                if self.$group.$field != v {
                    self.$group.$field = v;
                }
                self
            }
        )+
    };
}

macro_rules! set_val {
    ($($name:ident: $ty:ty),+ $(,)?) => {
        $(
            #[inline]
            pub fn $name(mut self, value: $ty) -> Self {
                self.$name = value.into();
                self
            }
        )+
    };
    (@in $group:ident { $($name:ident => $field:ident: $ty:ty),+ $(,)? }) => {
        $(
            #[inline]
            pub fn $name(mut self, value: $ty) -> Self {
                let v = value.into();
                if self.$group.$field != v {
                    self.$group.$field = v;
                }
                self
            }
        )+
    };
}

/// Write a `PaintColor` directly into its canonical `paint_colors` slot.
macro_rules! set_color {
    ($($name:ident => $slot:ident),+ $(,)?) => {
        $(
            #[inline]
            pub fn $name(mut self, value: impl Into<crate::style_model::PaintColor>) -> Self {
                let pc = Some(value.into());
                if self.paint_colors.$slot != pc {
                    self.paint_colors.$slot = pc;
                }
                self
            }
        )+
    };
}

impl PaintStyle {
    set_opt! {
        visibility: VisibilitySpec,
        border_radii: [LengthSpec; 4],
        elevation: crate::ElevationRole,
        border_image: BorderImageSpec,
        content_image: BackgroundImage,
        object_fit: BackgroundImageFit,
        object_position: BackgroundPosition,
        mask: MaskImage,
        clip_path: ClipPath,
        filter: ColorFilter,
        backdrop_filter: BackdropFilter,
    }

    set_val! {
        box_shadows: Vec<BoxShadowSpec>,
        text_shadows: Vec<TextShadowSpec>,
        outline: OutlineSpec,
        mix_blend: MixBlendMode,
        wide_filter_blur: bool,
        motion_shutter: f32,
        background_layers: Vec<BackgroundImage>,
    }
}

impl LayoutStyle {
    set_opt! {
        direction: FlexDirection,
        dir: DirSpec,
        display: DisplaySpec,
        z_index: i32,
        gap: LengthSpec,
        row_gap: LengthSpec,
        column_gap: LengthSpec,
        padding: LengthSpec,
        padding_top: LengthSpec,
        padding_right: LengthSpec,
        padding_bottom: LengthSpec,
        padding_left: LengthSpec,
        margin: LengthSpec,
        margin_top: LengthSpec,
        margin_right: LengthSpec,
        margin_bottom: LengthSpec,
        margin_left: LengthSpec,
        offset_top: LengthSpec,
        offset_right: LengthSpec,
        offset_bottom: LengthSpec,
        offset_left: LengthSpec,
        width: LengthSpec,
        height: LengthSpec,
        min_width: LengthSpec,
        max_width: LengthSpec,
        min_height: LengthSpec,
        max_height: LengthSpec,
        align_self: AlignSpec,
        justify_items: AlignSpec,
        justify_self: AlignSpec,
        flex_grow: f32,
        flex_shrink: f32,
        flex_basis: LengthSpec,
        pointer_events: PointerEventsSpec,
        hit_test: HitTestBehavior,
        user_select: UserSelectSpec,
        aspect_ratio: f32,
        font_size: f32,
        font_weight: u16,
        font_italic: bool,
        line_height: LineHeightSpec,
        opacity: f32,
        border_radius: f32,
        border_width: f32,
        border_style: BorderStyle,
    }

    set_opt!(@in transforms {
        transform => transform: PaintTransform,
        relative_translation => relative_translation: crate::RelativeTranslation,
        transform_3d => transform_3d: PaintMat4,
        transform_origin => origin: TransformOrigin,
        css_perspective => css_perspective: f32,
        perspective_origin => perspective_origin: TransformOrigin,
    });

    set_opt!(@in text_ext {
        line_clamp => line_clamp: u16,
        word_break => word_break: WordBreakSpec,
        overflow_wrap => overflow_wrap: OverflowWrapSpec,
        hyphens => hyphens: crate::typography::HyphensSpec,
        dominant_baseline => dominant_baseline: crate::typography::DominantBaselineSpec,
        font_family => font_family: String,
        letter_spacing => letter_spacing: f32,
        text_decoration => text_decoration: TextDecorationLine,
        text_emphasis_style => text_emphasis_style: crate::typography::TextEmphasisStyle,
        text_emphasis_position => text_emphasis_position: crate::typography::TextEmphasisPosition,
        text_emphasis_color => text_emphasis_color: crate::typography::TextEmphasisColor,
        font_features => font_features: Vec<FontFeatureSetting>,
        placeholder_opacity => placeholder_opacity: f32,
    });

    set_opt!(@in grid {
        grid_columns => columns: Vec<GridTrack>,
        grid_rows => rows: Vec<GridTrack>,
        grid_auto_columns => auto_columns: Vec<GridTrack>,
        grid_auto_rows => auto_rows: Vec<GridTrack>,
        grid_auto_flow => auto_flow: GridAutoFlow,
        grid_columns_repeat => columns_repeat: GridRepeatAuto,
        grid_rows_repeat => rows_repeat: GridRepeatAuto,
        grid_template_areas => template_areas: GridTemplateAreas,
        grid_column_line_names => column_line_names: Vec<Vec<String>>,
        grid_row_line_names => row_line_names: Vec<Vec<String>>,
    });

    set_opt!(@in border_sides {
        border_top_width => top_width: f32,
        border_right_width => right_width: f32,
        border_bottom_width => bottom_width: f32,
        border_left_width => left_width: f32,
        border_top_style => top_style: BorderStyle,
        border_right_style => right_style: BorderStyle,
        border_bottom_style => bottom_style: BorderStyle,
        border_left_style => left_style: BorderStyle,
    });

    set_color! {
        color => color,
        background => background,
        border_color => border,
        border_top_color => border_top,
        border_right_color => border_right,
        border_bottom_color => border_bottom,
        border_left_color => border_left,
        outline_color => outline,
        selection_background => selection_background,
        selection_color => selection_color,
        placeholder_color => placeholder_color,
    }

    set_val! {
        flex_reverse: bool,
        order: i32,
        flex_wrap: FlexWrap,
        box_sizing: BoxSizing,
        position: PositionSpec,
        isolation: bool,
        allow_shrink: bool,
        align_items: AlignSpec,
        align_content: JustifySpec,
        justify_content: JustifySpec,
        overflow_x: OverflowSpec,
        overflow_y: OverflowSpec,
        text_overflow_ellipsis: bool,
        inert: bool,
        white_space: WhiteSpaceSpec,
        text_align: TextAlignSpec,
        hidden: bool,
        paint: PaintStyle,
    }

    set_val!(@in transforms {
        transform_box => transform_box: TransformBox,
        preserve_3d => preserve_3d: bool,
        backface_visibility => backface_visibility: BackfaceVisibility,
    });

    set_val!(@in text_ext {
        vertical_align => vertical_align: VerticalAlignSpec,
    });

    set_val!(@in logical_edges {
        logical_padding => padding: LogicalEdges,
        logical_margin => margin: LogicalEdges,
        logical_inset => inset: LogicalEdges,
    });

    set_val!(@in grid {
        grid_columns_subgrid => columns_subgrid: bool,
        grid_rows_subgrid => rows_subgrid: bool,
    });

    #[inline]
    pub fn grid_placement(mut self, value: GridPlacement) -> Self {
        if *self.grid.placement != value {
            self.grid.placement = if value == GridPlacement::default() {
                crate::shared::Shared::empty()
            } else {
                crate::shared::Shared::new(value)
            };
        }
        self
    }
}

/// In-place placement shorthands for the `&mut LayoutStyle` an L3
/// `with_layout` closure or `NodeStyle::layout_mut` edit hands out.
/// Each writes the fields a CSS author would write for the same intent, so
/// nothing downstream sees a new kind of value.
impl LayoutStyle {
    /// `position: absolute; inset: <px>` — out of flow, every edge `px` inside
    /// the containing block.
    pub fn set_absolute_inset(&mut self, px: f32) -> &mut Self {
        let edge = Some(LengthSpec::Px(px));
        self.position = PositionSpec::Absolute;
        self.offset_top = edge;
        self.offset_right = edge;
        self.offset_bottom = edge;
        self.offset_left = edge;
        self
    }

    /// `position: absolute; inset: 0` — covers the containing block.
    pub fn set_absolute_fill(&mut self) -> &mut Self {
        self.set_absolute_inset(0.0)
    }

    /// `width`, `min-width` and `max-width` all `px`: a column that neither
    /// grows nor shrinks with its content or its flex line.
    pub fn set_fixed_width(&mut self, px: f32) -> &mut Self {
        let width = Some(LengthSpec::Px(px));
        self.width = width;
        self.min_width = width;
        self.max_width = width;
        self
    }

    /// `height`, `min-height` and `max-height` all `px`.
    pub fn set_fixed_height(&mut self, px: f32) -> &mut Self {
        let height = Some(LengthSpec::Px(px));
        self.height = height;
        self.min_height = height;
        self.max_height = height;
        self
    }

    /// Take `property` from the installed theme: a step
    /// ([`crate::SpacingStep`], [`crate::RadiusTier`], [`crate::TypeRole`]),
    /// or a [`ThemeExpr`] such as two hairlines or a step and a few pixels
    /// more. It resolves with the theme and follows a change of it, over any
    /// number the field holds.
    ///
    /// ```
    /// use nana_ui_core::{LayoutStyle, RadiusTier, SpacingStep, ThemeProperty};
    ///
    /// let mut layout = LayoutStyle::default();
    /// layout
    ///     .set_theme(ThemeProperty::Gap, SpacingStep::Sm)
    ///     .set_theme(ThemeProperty::BorderRadius, RadiusTier::Md);
    /// ```
    pub fn set_theme(&mut self, property: ThemeProperty, value: impl Into<ThemeExpr>) -> &mut Self {
        self.theme.set(property, Some(value.into()));
        self
    }

    fn set_theme_edges(
        &mut self,
        property: fn(PhysicalEdge) -> ThemeProperty,
        edges: impl IntoIterator<Item = PhysicalEdge>,
        value: ThemeExpr,
    ) -> &mut Self {
        for edge in edges {
            self.theme.set(property(edge), Some(value.clone()));
        }
        self
    }

    /// [`Self::set_theme`] for the padding of the given sides, the others
    /// left as they are:
    /// `set_theme_padding(PhysicalEdge::HORIZONTAL, SpacingStep::Lg)`.
    pub fn set_theme_padding(
        &mut self,
        edges: impl IntoIterator<Item = PhysicalEdge>,
        value: impl Into<ThemeExpr>,
    ) -> &mut Self {
        self.set_theme_edges(ThemeProperty::padding, edges, value.into())
    }

    /// [`Self::set_theme`] for the margin of the given sides. A negative one
    /// is `ThemeExpr::from(step).scaled(-1.0)`.
    pub fn set_theme_margin(
        &mut self,
        edges: impl IntoIterator<Item = PhysicalEdge>,
        value: impl Into<ThemeExpr>,
    ) -> &mut Self {
        self.set_theme_edges(ThemeProperty::margin, edges, value.into())
    }

    /// [`Self::set_theme`] for how far a positioned box stands from the given
    /// sides.
    pub fn set_theme_offset(
        &mut self,
        edges: impl IntoIterator<Item = PhysicalEdge>,
        value: impl Into<ThemeExpr>,
    ) -> &mut Self {
        self.set_theme_edges(ThemeProperty::offset, edges, value.into())
    }

    /// [`Self::set_theme`] for the border width of the given sides:
    /// `set_theme_border([PhysicalEdge::Bottom], BorderWidth::Hairline)`.
    pub fn set_theme_border(
        &mut self,
        edges: impl IntoIterator<Item = PhysicalEdge>,
        value: impl Into<ThemeExpr>,
    ) -> &mut Self {
        self.set_theme_edges(ThemeProperty::border_width, edges, value.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::box_layout::{
        AlignSpec, BackgroundImage, BackgroundImageFit, BorderImageSlice, BorderImageSpec,
        BorderStyle, BoxShadowSpec, BoxSizing, ClipInset, ClipPath, DirSpec, DisplaySpec,
        FlexDirection, FlexWrap, GridAutoFlow, GridLine, GridPlacement, GridTrack, JustifySpec,
        LengthSpec, MixBlendMode, OverflowSpec, PaintTransform, PointerEventsSpec, PositionSpec,
        TextAlignSpec, TransformBox, VisibilitySpec, WhiteSpaceSpec,
    };
    use crate::style_model::PaintColor;

    #[test]
    fn placement_shorthands_write_css_fields() {
        let mut layout = LayoutStyle::default();
        layout.set_absolute_inset(4.0).set_fixed_height(36.0);
        assert_eq!(layout.position, PositionSpec::Absolute);
        for edge in [
            layout.offset_top,
            layout.offset_right,
            layout.offset_bottom,
            layout.offset_left,
        ] {
            assert_eq!(edge, Some(LengthSpec::Px(4.0)));
        }
        for height in [layout.height, layout.min_height, layout.max_height] {
            assert_eq!(height, Some(LengthSpec::Px(36.0)));
        }
        layout.set_absolute_fill().set_fixed_width(12.0);
        assert_eq!(layout.offset_left, Some(LengthSpec::Px(0.0)));
        assert_eq!(layout.max_width, Some(LengthSpec::Px(12.0)));
    }

    #[test]
    fn theme_steps_reach_single_sides_and_follow_the_theme() {
        use crate::{
            BorderWidth, CompiledTheme, PhysicalEdge, SpacingStep, ThemeAppearance, ThemeExpr,
            ThemeProperty, builtin_theme,
        };
        let theme: &CompiledTheme = builtin_theme(ThemeAppearance::Dark);
        let (lg, hairline) = (
            theme.spacing().resolve(SpacingStep::Lg),
            theme.border().resolve(BorderWidth::Hairline),
        );
        let mut layout = LayoutStyle {
            padding_top: Some(LengthSpec::Px(3.0)),
            padding_left: Some(LengthSpec::Px(99.0)),
            ..LayoutStyle::default()
        };
        layout
            .set_theme(ThemeProperty::Gap, SpacingStep::Lg)
            .set_theme_padding(PhysicalEdge::HORIZONTAL, SpacingStep::Lg)
            .set_theme_margin(
                [PhysicalEdge::Left],
                ThemeExpr::from(BorderWidth::Hairline).scaled(-1.0),
            )
            .set_theme_offset(
                PhysicalEdge::VERTICAL,
                ThemeExpr::from(SpacingStep::Lg).offset(1.0),
            )
            .set_theme_border([PhysicalEdge::Bottom], BorderWidth::Hairline);
        let expressions = layout.theme.clone();
        expressions.apply(&mut layout, theme);
        let px = |value: f32| Some(LengthSpec::Px(value));
        assert_eq!(layout.gap, px(lg));
        assert_eq!(
            (layout.padding_left, layout.padding_right),
            (px(lg), px(lg))
        );
        assert_eq!(
            layout.padding_top,
            px(3.0),
            "a side not named keeps its own"
        );
        assert_eq!(
            (layout.margin_left, layout.margin_right),
            (px(-hairline), None)
        );
        assert_eq!(
            (layout.offset_top, layout.offset_bottom, layout.offset_left),
            (px(lg + 1.0), px(lg + 1.0), None)
        );
        assert_eq!(layout.border_sides.bottom_width, Some(hairline));
        assert_eq!(layout.border_sides.top_width, None);
    }

    #[test]
    fn layout_style_builders_cover_declared_fields() {
        let styled = LayoutStyle::default()
            .direction(FlexDirection::Row)
            .dir(DirSpec::Rtl)
            .flex_reverse(true)
            .order(-1)
            .flex_wrap(FlexWrap::Wrap)
            .display(DisplaySpec::Grid)
            .box_sizing(BoxSizing::ContentBox)
            .position(PositionSpec::Relative)
            .z_index(3)
            .isolation(true)
            .transform(PaintTransform::default())
            .transform_origin(TransformOrigin::default())
            .transform_box(TransformBox::ContentBox)
            .css_perspective(400.0)
            .preserve_3d(true)
            .gap(LengthSpec::Px(8.0))
            .row_gap(LengthSpec::Px(4.0))
            .column_gap(LengthSpec::Px(6.0))
            .padding(LengthSpec::Px(1.0))
            .padding_top(LengthSpec::Px(2.0))
            .padding_right(LengthSpec::Px(3.0))
            .padding_bottom(LengthSpec::Px(4.0))
            .padding_left(LengthSpec::Px(5.0))
            .margin(LengthSpec::Px(1.0))
            .margin_top(LengthSpec::Px(2.0))
            .margin_right(LengthSpec::Px(3.0))
            .margin_bottom(LengthSpec::Px(4.0))
            .margin_left(LengthSpec::Px(5.0))
            .offset_top(LengthSpec::Px(1.0))
            .offset_right(LengthSpec::Px(2.0))
            .offset_bottom(LengthSpec::Px(3.0))
            .offset_left(LengthSpec::Px(4.0))
            .width(LengthSpec::Px(100.0))
            .height(LengthSpec::Px(50.0))
            .min_width(LengthSpec::Px(10.0))
            .max_width(LengthSpec::Px(200.0))
            .min_height(LengthSpec::Px(8.0))
            .max_height(LengthSpec::Px(80.0))
            .allow_shrink(true)
            .align_items(AlignSpec::Center)
            .align_self(AlignSpec::End)
            .align_content(JustifySpec::SpaceBetween)
            .justify_content(JustifySpec::End)
            .justify_items(AlignSpec::Stretch)
            .justify_self(AlignSpec::Center)
            .flex_grow(1.0)
            .flex_shrink(0.0)
            .flex_basis(LengthSpec::Px(40.0))
            .overflow_x(OverflowSpec::Hidden)
            .overflow_y(OverflowSpec::Auto)
            .text_overflow_ellipsis(true)
            .line_clamp(2)
            .pointer_events(PointerEventsSpec::None)
            .white_space(WhiteSpaceSpec::Pre)
            .aspect_ratio(1.5)
            .text_align(TextAlignSpec::Center)
            .font_size(16.0)
            .font_weight(700)
            .font_italic(true)
            .font_family("Inter".into())
            .letter_spacing(0.2)
            .color([1.0, 0.0, 0.0, 1.0])
            .font_features(Vec::new())
            .placeholder_color([0.0, 0.0, 0.0, 0.5])
            .placeholder_opacity(0.4)
            .grid_columns(vec![GridTrack::Px(80.0)])
            .grid_rows(vec![GridTrack::Fr(1.0)])
            .grid_auto_flow(GridAutoFlow::Column)
            .grid_placement(GridPlacement {
                column_start: GridLine::Index(1),
                column_end: GridLine::Auto,
                row_start: GridLine::Auto,
                row_end: GridLine::Auto,
                area: None,
            })
            .hidden(true)
            .opacity(0.5)
            .background([0.1, 0.2, 0.3, 1.0])
            .border_radius(8.0)
            .border_width(1.0)
            .border_top_width(2.0)
            .border_right_width(3.0)
            .border_bottom_width(4.0)
            .border_left_width(5.0)
            .border_color([0.0, 0.0, 0.0, 1.0])
            .border_style(BorderStyle::Solid)
            .paint(
                PaintStyle::default()
                    .visibility(VisibilitySpec::Hidden)
                    .box_shadows(vec![BoxShadowSpec {
                        offset_x: 1.0,
                        offset_y: 2.0,
                        blur_radius: 3.0,
                        spread_radius: 0.0,
                        color: [0.0, 0.0, 0.0, 0.4].into(),
                        inset: false,
                    }])
                    .mix_blend(MixBlendMode::Multiply)
                    .background_layers(vec![BackgroundImage::url("tile.png")])
                    .object_fit(BackgroundImageFit::Cover)
                    .clip_path(ClipPath::Inset(ClipInset {
                        top: LengthSpec::Px(1.0),
                        right: LengthSpec::Px(2.0),
                        bottom: LengthSpec::Px(3.0),
                        left: LengthSpec::Px(4.0),
                        round: None,
                    })),
            );

        assert_ne!(styled, LayoutStyle::default());
        assert_eq!(styled.direction, Some(FlexDirection::Row));
        assert_eq!(styled.display, Some(DisplaySpec::Grid));
        assert_eq!(styled.position, PositionSpec::Relative);
        assert_eq!(
            styled.grid.columns.as_deref(),
            Some(&[GridTrack::Px(80.0)][..])
        );
        assert_eq!(styled.paint.visibility, Some(VisibilitySpec::Hidden));
        assert_eq!(styled.paint.mix_blend, MixBlendMode::Multiply);
    }

    #[test]
    fn color_builders_sync_authoring_slots_without_resetting_other_sides() {
        let stale = PaintColor::Oklch {
            l: 0.62,
            c: 0.14,
            h: Some(280.0),
            alpha: 0.8,
        };
        let color = [0.9, 0.2, 0.1, 1.0];
        let background = [0.1, 0.2, 0.3, 0.9];
        let selection_background = [0.3, 0.4, 0.5, 0.8];
        let selection_color = [0.8, 0.7, 0.6, 1.0];
        let border = [0.2, 0.3, 0.4, 1.0];
        let border_top = [0.4, 0.3, 0.2, 1.0];

        let mut style = LayoutStyle::default();
        style.paint_colors.color = Some(stale);
        style.paint_colors.background = Some(stale);
        style.paint_colors.selection_background = Some(stale);
        style.paint_colors.selection_color = Some(stale);
        style.paint_colors.border = Some(stale);
        style.paint_colors.border_top = Some(stale);
        style.paint_colors.border_right = Some(stale);

        let style = style
            .color(color)
            .background(background)
            .selection_background(selection_background)
            .selection_color(selection_color)
            .border_color(border)
            .border_top_color(border_top);

        assert_eq!(style.paint_colors.color, Some(PaintColor::srgb(color)));
        assert_eq!(
            style.paint_colors.background,
            Some(PaintColor::srgb(background))
        );
        assert_eq!(
            style.paint_colors.selection_background,
            Some(PaintColor::srgb(selection_background))
        );
        assert_eq!(
            style.paint_colors.selection_color,
            Some(PaintColor::srgb(selection_color))
        );
        assert_eq!(style.paint_colors.border, Some(PaintColor::srgb(border)));
        assert_eq!(
            style.paint_colors.border_top,
            Some(PaintColor::srgb(border_top))
        );
        // The uniform setter intentionally leaves another side's explicit
        // authoring value intact; side precedence remains compatible.
        assert_eq!(style.paint_colors.border_right, Some(stale));
        assert_eq!(style.color_srgb(), Some(color));
        assert_eq!(style.resolved_border_color(), Some(border));
        assert_eq!(
            style.resolved_border_side_colors()[0],
            Some(PaintColor::srgb(border_top))
        );
    }

    #[test]
    fn paint_style_builders_round_trip() {
        let paint = PaintStyle::default()
            .visibility(VisibilitySpec::Hidden)
            .border_radii([LengthSpec::Px(1.0); 4])
            .box_shadows(vec![BoxShadowSpec {
                offset_x: 0.0,
                offset_y: 1.0,
                blur_radius: 2.0,
                spread_radius: 0.0,
                color: [0.0, 0.0, 0.0, 0.3].into(),
                inset: false,
            }])
            .mix_blend(MixBlendMode::Screen)
            .border_image(BorderImageSpec {
                source: BackgroundImage::url("frame.png"),
                slice: [BorderImageSlice::Number(10.0); 4],
                fill: true,
            })
            .background_layers(vec![BackgroundImage::url("bg.png")])
            .content_image(BackgroundImage::url("img.png"))
            .object_fit(BackgroundImageFit::Contain)
            .clip_path(ClipPath::Inset(ClipInset {
                top: LengthSpec::Px(0.0),
                right: LengthSpec::Px(0.0),
                bottom: LengthSpec::Px(0.0),
                left: LengthSpec::Px(0.0),
                round: None,
            }));
        assert_ne!(paint, PaintStyle::default());
        assert_eq!(paint.visibility, Some(VisibilitySpec::Hidden));
        assert!(paint.border_image.is_some());
    }
}
