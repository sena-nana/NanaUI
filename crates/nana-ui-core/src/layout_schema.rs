//! Single declarative schema for [`crate::LayoutStyle`] and all nested style groups.
//!
//! One source of truth consumed by:
//! - [`crate::box_layout::style`] (`LayoutStyle::eq_ignoring_opacity`)
//! - [`crate::layout_overlay`] (`Overlay` leaf-by-leaf overlay across all 14 structs)
//! - [`crate::style_patch`] (`StyleOp`, `STYLE_OP_COUNT`, `sample_style_ops`, `set::*`)
//! - [`crate::layout_style_change`] (`Field`, `differing_fields`, `copy_fields`, `changed_fields`, `with_fields_of`)
//! - `nana-ui-css` (`codegen::emit_style_op_rust`)

/// Invoke `$cb` with the full [`crate::LayoutStyle`] field schema.
///
/// Any extra leading arguments before `;` are forwarded before the schema blocks so
/// callers inside other crates (`nana-ui-css`, etc.) can bind local variables without
/// intermediate wrapper macros.
#[macro_export]
macro_rules! with_layout_schema {
    ($($cb:ident)::+ $(; $($extra:tt)*)?) => {
        $($cb)::+! {
            $($($extra)* ;)?
            top {
                [LayoutIsolation => layout_isolation: bool, (FLOW_STRUCTURE), true],
                [Direction => direction: Option<$crate::FlexDirection>, (WRITING by same_direction), Some($crate::FlexDirection::Row)],
                [Dir => dir: Option<$crate::DirSpec>, (WRITING), Some($crate::DirSpec::Rtl)],
                [WritingMode => writing_mode: Option<$crate::WritingModeSpec>, (WRITING), Some($crate::WritingModeSpec::VerticalRl)],
                [FlexReverse => flex_reverse: bool, (FLOW_STRUCTURE), true],
                [Order => order: i32, (FLOW_STRUCTURE), 2],
                [FlexWrap => flex_wrap: $crate::FlexWrap, (FLOW_STRUCTURE), $crate::FlexWrap::Wrap],
                [EqualWrap => equal_wrap: bool, (FLOW_STRUCTURE), true],
                [Display => display: Option<$crate::DisplaySpec>, (FLOW_STRUCTURE), Some($crate::DisplaySpec::Grid)],
                [BoxSizing => box_sizing: $crate::BoxSizing, (SIZING_BOTH), $crate::BoxSizing::ContentBox],
                [Position => position: $crate::PositionSpec, (POSITION), $crate::PositionSpec::Relative],
                [Anchor => anchor: Option<std::sync::Arc<$crate::AnchorSpec>>, (POSITION), Some(std::sync::Arc::new($crate::AnchorSpec {
                    rect: [10.0, 20.0, 100.0, 32.0],
                    placement: $crate::PopoverPlacement::Bottom,
                    alignment: $crate::PopoverAlignment::Start,
                    gap: 4.0,
                    room: None,
                    cap: false,
                }))],
                [ZIndex => z_index: Option<i32>, (STACKING), Some(10)],
                [Isolation => isolation: bool, (STACKING), true],
                [Gap => gap: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(8.0))],
                [RowGap => row_gap: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(6.0))],
                [ColumnGap => column_gap: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(12.0))],
                [Padding => padding: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(12.0))],
                [PaddingTop => padding_top: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(4.0))],
                [PaddingRight => padding_right: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(8.0))],
                [PaddingBottom => padding_bottom: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(4.0))],
                [PaddingLeft => padding_left: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(8.0))],
                [Margin => margin: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(4.0))],
                [MarginTop => margin_top: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(2.0))],
                [MarginRight => margin_right: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(6.0))],
                [MarginBottom => margin_bottom: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(2.0))],
                [MarginLeft => margin_left: Option<$crate::LengthSpec>, (SPACING), Some($crate::LengthSpec::Px(6.0))],
                [OffsetTop => offset_top: Option<$crate::LengthSpec>, (POSITION), Some($crate::LengthSpec::Px(1.0))],
                [OffsetRight => offset_right: Option<$crate::LengthSpec>, (POSITION), Some($crate::LengthSpec::Px(2.0))],
                [OffsetBottom => offset_bottom: Option<$crate::LengthSpec>, (POSITION), Some($crate::LengthSpec::Px(3.0))],
                [OffsetLeft => offset_left: Option<$crate::LengthSpec>, (POSITION), Some($crate::LengthSpec::Px(4.0))],
                [Width => width: Option<$crate::LengthSpec>, (WIDTH), Some($crate::LengthSpec::Px(120.0))],
                [Height => height: Option<$crate::LengthSpec>, (HEIGHT), Some($crate::LengthSpec::Px(40.0))],
                [MinWidth => min_width: Option<$crate::LengthSpec>, (WIDTH), Some($crate::LengthSpec::Px(60.0))],
                [MaxWidth => max_width: Option<$crate::LengthSpec>, (WIDTH), Some($crate::LengthSpec::Px(320.0))],
                [MinHeight => min_height: Option<$crate::LengthSpec>, (HEIGHT), Some($crate::LengthSpec::Px(24.0))],
                [MaxHeight => max_height: Option<$crate::LengthSpec>, (HEIGHT), Some($crate::LengthSpec::Px(240.0))],
                [AllowShrink => allow_shrink: bool, (SIZING_BOTH), true],
                [AlignItems => align_items: $crate::AlignSpec, (ALIGNMENT), $crate::AlignSpec::Center],
                [AlignSelf => align_self: Option<$crate::AlignSpec>, (ALIGNMENT), Some($crate::AlignSpec::Stretch)],
                [AlignContent => align_content: $crate::JustifySpec, (ALIGNMENT), $crate::JustifySpec::Center],
                [JustifyContent => justify_content: $crate::JustifySpec, (ALIGNMENT), $crate::JustifySpec::SpaceBetween],
                [JustifyItems => justify_items: Option<$crate::AlignSpec>, (ALIGNMENT), Some($crate::AlignSpec::Center)],
                [JustifySelf => justify_self: Option<$crate::AlignSpec>, (ALIGNMENT), Some($crate::AlignSpec::End)],
                [FlexGrow => flex_grow: Option<f32>, (FLEX_SIZING), Some(1.0)],
                [FlexShrink => flex_shrink: Option<f32>, (FLEX_SIZING), Some(1.0)],
                [FlexBasis => flex_basis: Option<$crate::LengthSpec>, (FLEX_SIZING), Some($crate::LengthSpec::Px(100.0))],
                [Adaptation => adaptation: Option<std::sync::Arc<$crate::dynamic_layout::AdaptationProfile>>, (FLEX_SIZING), Some(std::sync::Arc::new($crate::dynamic_layout::AdaptationProfile::default()))],
                [OverflowX => overflow_x: $crate::OverflowSpec, (SCROLL), $crate::OverflowSpec::Hidden],
                [OverflowY => overflow_y: $crate::OverflowSpec, (SCROLL), $crate::OverflowSpec::Auto],
                [TextOverflowEllipsis => text_overflow_ellipsis: bool, (TEXT_LAYOUT), true],
                [PointerEvents => pointer_events: Option<$crate::PointerEventsSpec>, (INTERACTION), Some($crate::PointerEventsSpec::None)],
                [HitTest => hit_test: Option<$crate::HitTestBehavior>, (INTERACTION), Some($crate::HitTestBehavior::Drag)],
                [Inert => inert: bool, (INERT), true],
                [Cursor => cursor: Option<$crate::CursorSpec>, (CURSOR), Some($crate::CursorSpec::Pointer)],
                [UserSelect => user_select: Option<$crate::UserSelectSpec>, (CURSOR), Some($crate::UserSelectSpec::Text)],
                [WhiteSpace => white_space: $crate::WhiteSpaceSpec, (TEXT_LAYOUT), $crate::WhiteSpaceSpec::Nowrap],
                [AspectRatio => aspect_ratio: Option<f32>, (SIZING_BOTH), Some(16.0 / 9.0)],
                [TextAlign => text_align: $crate::TextAlignSpec, (TEXT_LAYOUT), $crate::TextAlignSpec::Center],
                [FontSize => font_size: Option<f32>, (FONT), Some(14.0)],
                [FontWeight => font_weight: Option<u16>, (FONT), Some(600)],
                [FontItalic => font_italic: Option<bool>, (TEXT_LAYOUT), Some(true)],
                [LineHeight => line_height: Option<$crate::LineHeightSpec>, (FONT), Some($crate::LineHeightSpec::Relative(1.4))],
                [Hidden => hidden: bool, (VISIBILITY), true],
                [Opacity => opacity: Option<f32>, (PAINT), Some(0.8)],
                [BorderRadius => border_radius: Option<f32>, (PAINT), Some(8.0)],
                [BorderWidth => border_width: Option<f32>, (BORDER_GEOMETRY), Some(1.0)],
                [BorderStyle => border_style: Option<$crate::BorderStyle>, (BORDER_STYLE), Some($crate::BorderStyle::Solid)],
            }
            groups {
                group theme: ThemeLayout, opaque(NONE) {
                    fields {
                        [ThemeGap => gap: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeRowGap => row_gap: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeColumnGap => column_gap: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemePadding => padding: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemePaddingTop => padding_top: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemePaddingRight => padding_right: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemePaddingBottom => padding_bottom: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemePaddingLeft => padding_left: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMargin => margin: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMarginTop => margin_top: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMarginRight => margin_right: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMarginBottom => margin_bottom: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMarginLeft => margin_left: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeOffsetTop => offset_top: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeOffsetRight => offset_right: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeOffsetBottom => offset_bottom: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeOffsetLeft => offset_left: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeWidth => width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeHeight => height: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMinWidth => min_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMaxWidth => max_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMinHeight => min_height: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeMaxHeight => max_height: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeFlexBasis => flex_basis: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeFontSize => font_size: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeFontWeight => font_weight: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeLineHeight => line_height: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeLetterSpacing => letter_spacing: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderWidth => border_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderTopWidth => border_top_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderRightWidth => border_right_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderBottomWidth => border_bottom_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderLeftWidth => border_left_width: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderRadius => border_radius: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderTopLeftRadius => border_top_left_radius: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderTopRightRadius => border_top_right_radius: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderBottomRightRadius => border_bottom_right_radius: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeBorderBottomLeftRadius => border_bottom_left_radius: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                        [ThemeScrollbarRoom => scrollbar_room: Option<$crate::ThemeExpr>, (NONE), Some($crate::style_patch::sample_theme_expr())],
                    }
                    nested {}
                }
                group paint_colors: PaintColorSlots, opaque(PAINT) {
                    fields {
                        [Color => color: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [Background => background: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [BorderColor => border: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [BorderTopColor => border_top: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [BorderRightColor => border_right: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [BorderBottomColor => border_bottom: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [BorderLeftColor => border_left: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [OutlineColor => outline: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [SelectionBackground => selection_background: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [SelectionColor => selection_color: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                        [PlaceholderColor => placeholder_color: Option<$crate::PaintColor>, (NONE), Some($crate::style_patch::sample_paint_color())],
                    }
                    nested {}
                }
                group transforms: TransformStyle, expand(FIELDS) {
                    fields {
                        [Transform => transform: Option<$crate::PaintTransform>, (transforms_transform: TRANSFORM), Some($crate::PaintTransform::scaling(1.05, 1.05))],
                        [RelativeTranslation => relative_translation: Option<$crate::RelativeTranslation>, (transforms_relative_translation: TRANSFORM), Some($crate::RelativeTranslation { ew: -0.5, ..$crate::RelativeTranslation::ZERO })],
                        [Transform3d => transform_3d: Option<$crate::PaintMat4>, (transforms_transform_3d: TRANSFORM), Some($crate::PaintMat4::translation(4.0, 0.0, 0.0))],
                        [TransformOrigin => origin: Option<$crate::TransformOrigin>, (transforms_origin: TRANSFORM), Some($crate::TransformOrigin {
                            x: $crate::LengthSpec::Px(10.0),
                            y: $crate::LengthSpec::Px(20.0),
                        })],
                        [CssPerspective => css_perspective: Option<f32>, (transforms_css_perspective: TRANSFORM), Some(800.0)],
                        [PerspectiveOrigin => perspective_origin: Option<$crate::TransformOrigin>, (transforms_perspective_origin: TRANSFORM), Some($crate::TransformOrigin {
                            x: $crate::LengthSpec::Percent(25.0),
                            y: $crate::LengthSpec::Percent(75.0),
                        })],
                        [Preserve3d => preserve_3d: bool, (transforms_preserve_3d: TRANSFORM), true],
                        [BackfaceVisibility => backface_visibility: $crate::BackfaceVisibility, (transforms_backface_visibility: TRANSFORM), $crate::BackfaceVisibility::Hidden],
                        [TransformBox => transform_box: $crate::TransformBox, (transforms_transform_box: TRANSFORM), $crate::TransformBox::ContentBox],
                    }
                    nested {}
                }
                group logical_edges: LogicalBoxEdges, expand(FIELDS) {
                    fields {}
                    nested {
                        padding: plain LogicalEdges, (logical_padding: SPACING) {
                            [LogicalPaddingInlineStart => inline_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalPaddingInlineEnd => inline_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalPaddingBlockStart => block_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                            [LogicalPaddingBlockEnd => block_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                        }
                        margin: plain LogicalEdges, (logical_margin: SPACING) {
                            [LogicalMarginInlineStart => inline_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalMarginInlineEnd => inline_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalMarginBlockStart => block_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                            [LogicalMarginBlockEnd => block_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                        }
                        inset: plain LogicalEdges, (logical_inset: POSITION) {
                            [LogicalInsetInlineStart => inline_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalInsetInlineEnd => inline_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(8.0))],
                            [LogicalInsetBlockStart => block_start: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                            [LogicalInsetBlockEnd => block_end: Option<$crate::LengthSpec>, Some($crate::LengthSpec::Px(4.0))],
                        }
                    }
                }
                group text_ext: TextStyleExt, expand(FIELDS) {
                    fields {
                        [FontFamily => font_family: Option<String>, (text_ext_font_family: FONT), Some("Inter".into())],
                        [LetterSpacing => letter_spacing: Option<f32>, (text_ext_letter_spacing: FONT), Some(0.5)],
                        [LineClamp => line_clamp: Option<u16>, (text_ext_line_clamp: TEXT_LAYOUT), Some(3)],
                        [WordBreak => word_break: Option<$crate::WordBreakSpec>, (text_ext_word_break: TEXT_LAYOUT), Some($crate::WordBreakSpec::BreakAll)],
                        [OverflowWrap => overflow_wrap: Option<$crate::OverflowWrapSpec>, (text_ext_overflow_wrap: TEXT_LAYOUT), Some($crate::OverflowWrapSpec::Anywhere)],
                        [TextDecoration => text_decoration: Option<$crate::TextDecorationLine>, (text_ext_text_decoration: PAINT), Some($crate::TextDecorationLine {
                            underline: true,
                            line_through: false,
                            overline: false,
                        })],
                        [TextEmphasisStyle => text_emphasis_style: Option<$crate::typography::TextEmphasisStyle>, (text_ext_text_emphasis_style: TEXT_LAYOUT), Some($crate::typography::TextEmphasisStyle::Mark {
                            shape: Some($crate::typography::TextEmphasisShape::Dot),
                            open: false,
                        })],
                        [TextEmphasisPosition => text_emphasis_position: Option<$crate::typography::TextEmphasisPosition>, (text_ext_text_emphasis_position: TEXT_LAYOUT), Some($crate::typography::TextEmphasisPosition::UNDER)],
                        [TextEmphasisColor => text_emphasis_color: Option<$crate::typography::TextEmphasisColor>, (text_ext_text_emphasis_color: PAINT), Some($crate::typography::TextEmphasisColor::Color($crate::style_patch::sample_paint_color()))],
                        [FontFeatures => font_features: Option<Vec<$crate::FontFeatureSetting>>, (text_ext_font_features: FONT), Some(vec![
                            $crate::FontFeatureSetting {
                                tag: *b"liga",
                                value: 1,
                            },
                        ])],
                        [FontVariationSettings => font_variation_settings: Option<Vec<$crate::typography::FontVariationSetting>>, (text_ext_font_variation_settings: FONT), Some(vec![
                            $crate::typography::FontVariationSetting {
                                tag: *b"wght",
                                value: 550.0,
                            },
                        ])],
                        [FontKerning => font_kerning: Option<$crate::typography::FontKerningSpec>, (text_ext_font_kerning: FONT), Some($crate::typography::FontKerningSpec::None)],
                        [LineBreak => line_break: Option<$crate::typography::LineBreakSpec>, (text_ext_line_break: TEXT_LAYOUT), Some($crate::typography::LineBreakSpec::Strict)],
                        [Hyphens => hyphens: Option<$crate::typography::HyphensSpec>, (text_ext_hyphens: TEXT_LAYOUT), Some($crate::typography::HyphensSpec::Auto)],
                        [TextOrientation => text_orientation: Option<$crate::TextOrientationSpec>, (text_ext_text_orientation: WRITING), Some($crate::TextOrientationSpec::Upright)],
                        [DominantBaseline => dominant_baseline: Option<$crate::typography::DominantBaselineSpec>, (text_ext_dominant_baseline: ALIGNMENT), Some($crate::typography::DominantBaselineSpec::Central)],
                        [VerticalAlign => vertical_align: $crate::VerticalAlignSpec, (text_ext_vertical_align: ALIGNMENT), $crate::VerticalAlignSpec::Middle],
                        [PlaceholderOpacity => placeholder_opacity: Option<f32>, (text_ext_placeholder_opacity: PAINT), Some(0.6)],
                    }
                    nested {
                        text_typography: plain TextTypography, (text_ext_text_typography: TEXT_LAYOUT) {
                            [TextSpacingTrim => spacing_trim: Option<$crate::typography::TextSpacingTrimSpec>, Some($crate::typography::TextSpacingTrimSpec::Normal)],
                            [TextAutospace => autospace: Option<$crate::typography::TextAutospaceSpec>, Some($crate::typography::TextAutospaceSpec::Normal)],
                            [TextJustify => justify: Option<$crate::typography::TextJustifySpec>, Some($crate::typography::TextJustifySpec::InterCharacter)],
                            [TextWrapStyle => wrap_style: Option<$crate::typography::TextWrapStyleSpec>, Some($crate::typography::TextWrapStyleSpec::Pretty)],
                            [TextJustifyLines => justify_lines: Option<bool>, Some(true)],
                        }
                    }
                }
                group grid: GridStyle, expand(FIELDS) {
                    fields {
                        [GridColumns => columns: Option<Vec<$crate::GridTrack>>, (grid_columns: GRID), Some(vec![$crate::GridTrack::Fr(1.0)])],
                        [GridRows => rows: Option<Vec<$crate::GridTrack>>, (grid_rows: GRID), Some(vec![$crate::GridTrack::Px(40.0)])],
                        [GridAutoColumns => auto_columns: Option<Vec<$crate::GridTrack>>, (grid_auto_columns: GRID), Some(vec![$crate::GridTrack::Auto])],
                        [GridAutoRows => auto_rows: Option<Vec<$crate::GridTrack>>, (grid_auto_rows: GRID), Some(vec![$crate::GridTrack::Px(32.0)])],
                        [GridAutoFlow => auto_flow: Option<$crate::GridAutoFlow>, (grid_auto_flow: GRID), Some($crate::GridAutoFlow::RowDense)],
                        [GridColumnsRepeat => columns_repeat: Option<$crate::shared::Shared<$crate::GridRepeatAuto>>, (grid_columns_repeat: GRID), Some($crate::shared::Shared::new($crate::GridRepeatAuto {
                            tracks: vec![$crate::GridTrack::Px(80.0)],
                            ..$crate::GridRepeatAuto::default()
                        }))],
                        [GridRowsRepeat => rows_repeat: Option<$crate::shared::Shared<$crate::GridRepeatAuto>>, (grid_rows_repeat: GRID), Some($crate::shared::Shared::new($crate::GridRepeatAuto {
                            tracks: vec![$crate::GridTrack::Px(40.0)],
                            ..$crate::GridRepeatAuto::default()
                        }))],
                        [GridColumnsSubgrid => columns_subgrid: bool, (grid_columns_subgrid: GRID), true],
                        [GridRowsSubgrid => rows_subgrid: bool, (grid_rows_subgrid: GRID), true],
                        [GridTemplateAreas => template_areas: Option<$crate::GridTemplateAreas>, (grid_template_areas: GRID), Some($crate::GridTemplateAreas {
                            cells: vec![vec!["main".into()]],
                        })],
                        [GridColumnLineNames => column_line_names: Option<Vec<Vec<String>>>, (grid_column_line_names: GRID), Some(vec![vec!["start".into()]])],
                        [GridRowLineNames => row_line_names: Option<Vec<Vec<String>>>, (grid_row_line_names: GRID), Some(vec![vec!["top".into()]])],
                    }
                    nested {
                        placement: shared GridPlacement, (grid_placement: GRID) {
                            [GridColumnStart => column_start: $crate::GridLine, $crate::GridLine::Index(1)],
                            [GridColumnEnd => column_end: $crate::GridLine, $crate::GridLine::Span(2)],
                            [GridRowStart => row_start: $crate::GridLine, $crate::GridLine::Index(1)],
                            [GridRowEnd => row_end: $crate::GridLine, $crate::GridLine::Index(3)],
                            [GridArea => area: Option<String>, Some("header".into())],
                        }
                    }
                }
                group border_sides: BorderSides, expand(FIELDS) {
                    fields {
                        [BorderTopWidth => top_width: Option<f32>, (border_top_width: BORDER_GEOMETRY), Some(1.0)],
                        [BorderRightWidth => right_width: Option<f32>, (border_right_width: BORDER_GEOMETRY), Some(2.0)],
                        [BorderBottomWidth => bottom_width: Option<f32>, (border_bottom_width: BORDER_GEOMETRY), Some(3.0)],
                        [BorderLeftWidth => left_width: Option<f32>, (border_left_width: BORDER_GEOMETRY), Some(4.0)],
                        [BorderTopStyle => top_style: Option<$crate::BorderStyle>, (border_top_style: BORDER_STYLE), Some($crate::BorderStyle::Solid)],
                        [BorderRightStyle => right_style: Option<$crate::BorderStyle>, (border_right_style: BORDER_STYLE), Some($crate::BorderStyle::Dashed)],
                        [BorderBottomStyle => bottom_style: Option<$crate::BorderStyle>, (border_bottom_style: BORDER_STYLE), Some($crate::BorderStyle::Dotted)],
                        [BorderLeftStyle => left_style: Option<$crate::BorderStyle>, (border_left_style: BORDER_STYLE), Some($crate::BorderStyle::Solid)],
                    }
                    nested {}
                }
                group container: ContainerStyle, expand(FIELDS) {
                    fields {
                        [ContainerType => container_type: $crate::ContainerType, (container_type: CONTAINER), $crate::ContainerType::InlineSize],
                        [ContainerName => container_name: Vec<String>, (container_name: CONTAINER), vec!["sidebar".into()]],
                    }
                    nested {}
                }
                group paint: PaintStyle, opaque(PAINT) {
                    fields {
                        [BackgroundMaterial => background_material: Option<$crate::MaterialRef>, (NONE), Some($crate::style_patch::sample_material_ref())],
                        [BorderMaterial => border_material: Option<$crate::MaterialRef>, (NONE), Some($crate::style_patch::sample_material_ref())],
                        [TextMaterial => text_material: Option<$crate::MaterialRef>, (NONE), Some($crate::style_patch::sample_material_ref())],
                        [Visibility => visibility: Option<$crate::VisibilitySpec>, (NONE), Some($crate::VisibilitySpec::Hidden)],
                        [BorderRadii => border_radii: Option<[$crate::LengthSpec; 4]>, (NONE), Some([$crate::LengthSpec::Px(6.0); 4])],
                        [BoxShadows => box_shadows: Vec<$crate::BoxShadowSpec>, (NONE), vec![$crate::BoxShadowSpec {
                            offset_x: 0.0,
                            offset_y: 4.0,
                            blur_radius: 12.0,
                            spread_radius: 0.0,
                            color: $crate::style_patch::sample_paint_color(),
                            inset: false,
                        }]],
                        [Elevation => elevation: Option<$crate::ElevationRole>, (NONE), Some($crate::ElevationRole::Surface)],
                        [Scrollbar => scrollbar: Option<$crate::ScrollbarSkin>, (NONE), Some($crate::ScrollbarSkin {
                            thickness: Some(8.0),
                            ..$crate::ScrollbarSkin::default()
                        })],
                        [ScrollEdgeFade => scroll_edge_fade: Option<$crate::ScrollEdgeFade>, (NONE), Some($crate::ScrollEdgeFade::new(12.0, 12.0))],
                        [TextShadows => text_shadows: Vec<$crate::TextShadowSpec>, (NONE), vec![$crate::TextShadowSpec {
                            offset_x: 1.0,
                            offset_y: 1.0,
                            blur_radius: 2.0,
                            color: $crate::style_patch::sample_paint_color(),
                        }]],
                        [TextStroke => text_stroke: Option<$crate::TextStrokeSpec>, (NONE), Some($crate::TextStrokeSpec {
                            width: 1.0,
                            color: Some($crate::style_patch::sample_paint_color()),
                        })],
                        [PaintOrderStrokeFirst => paint_order_stroke_first: bool, (NONE), true],
                        [MixBlend => mix_blend: $crate::MixBlendMode, (NONE), $crate::MixBlendMode::Multiply],
                        [WideFilterBlur => wide_filter_blur: bool, (NONE), true],
                        [MotionShutter => motion_shutter: f32, (NONE), 0.5],
                        [BorderImage => border_image: Option<$crate::BorderImageSpec>, (NONE), Some($crate::BorderImageSpec::from_source($crate::BackgroundImage::url(
                            "nana://res/frame.png",
                        )))],
                        [BackgroundLayers => background_layers: Vec<$crate::BackgroundImage>, (NONE), vec![$crate::BackgroundImage::url("nana://res/bg.png")]],
                        [ContentImage => content_image: Option<$crate::BackgroundImage>, (NONE), Some($crate::BackgroundImage::url("nana://res/content.png"))],
                        [ObjectFit => object_fit: Option<$crate::BackgroundImageFit>, (NONE), Some($crate::BackgroundImageFit::Contain)],
                        [ObjectPosition => object_position: Option<$crate::BackgroundPosition>, (NONE), Some($crate::BackgroundPosition::default())],
                        [Mask => mask: Option<$crate::MaskImage>, (NONE), Some($crate::MaskImage::Url("nana://res/mask.png".into()))],
                        [ClipPath => clip_path: Option<$crate::ClipPath>, (NONE), Some($crate::ClipPath::Inset($crate::ClipInset {
                            top: $crate::LengthSpec::Px(4.0),
                            right: $crate::LengthSpec::Px(4.0),
                            bottom: $crate::LengthSpec::Px(4.0),
                            left: $crate::LengthSpec::Px(4.0),
                            round: Some($crate::LengthSpec::Px(2.0)),
                        }))],
                        [Filter => filter: Option<$crate::ColorFilter>, (NONE), Some($crate::ColorFilter {
                            blur_radius: 4.0,
                            ..$crate::ColorFilter::default()
                        })],
                        [BackdropFilter => backdrop_filter: Option<$crate::BackdropFilter>, (NONE), Some($crate::BackdropFilter {
                            blur_radius: 8.0,
                            saturate: 1.2,
                        })],
                    }
                    nested {
                        outline: plain OutlineSpec, (NONE) {
                            [OutlineWidth => width: f32, 2.0],
                            [OutlineStyle => style: $crate::OutlineStyle, $crate::OutlineStyle::Solid],
                        }
                    }
                }
            }
        }
    };
}
