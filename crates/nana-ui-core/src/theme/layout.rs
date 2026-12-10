//! Typed theme expressions retained until a theme is installed.
use super::{BorderWidth, CompiledTheme, LineRole, RadiusTier, SpacingStep, TextWeight, TypeRole};
use crate::{LayoutStyle, LengthSpec, LineHeightSpec};

/// A typed token reference; no strings are looked up on the runtime path.
/// More tokens may come, so a `match` on one needs a wildcard arm.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThemeToken {
    Space(SpacingStep),
    Type(TypeRole),
    Weight(TextWeight),
    Line(LineRole),
    Border(BorderWidth),
    Radius(RadiusTier),
    Control(crate::ControlSize),
    ControlPadding(crate::ControlPadding),
    /// A panel's padding across ([`super::SurfacePadding::Panel`] and
    /// `PanelX`, [`super::ThemeMetrics::panel_padding_x`]): what a Card or a
    /// settings group insets its content by, so a scroll area's gutter can
    /// name its card's own padding under any metrics.
    PanelPaddingX,
    /// Menu surface inner padding resolved via `MenuRecipe::surface_padding`.
    MenuSurfacePadding,
    /// Gap between adjacent items inside a menu surface via `MenuRecipe::item_gap`.
    MenuItemGap,
}
impl ThemeToken {
    pub fn resolve(self, theme: &CompiledTheme) -> f32 {
        match self {
            Self::Space(step) => theme.spacing().resolve(step),
            Self::Type(role) => theme.typography().size(role),
            Self::Weight(role) => theme.typography().weight(role) as f32,
            Self::Line(role) => theme.typography().line_height(role),
            Self::Border(role) => theme.border().resolve(role),
            Self::Radius(tier) => tier.resolve(theme.metrics()),
            Self::Control(size) => size.height_in(theme.metrics()),
            Self::ControlPadding(padding) => padding.resolve(theme.metrics()),
            Self::PanelPaddingX => super::SurfacePadding::Panel.resolve_x(theme.metrics()),
            Self::MenuSurfacePadding => theme
                .spacing()
                .resolve(theme.recipes().menu().surface_padding),
            Self::MenuItemGap => theme.spacing().resolve(theme.recipes().menu().item_gap),
        }
    }

    pub const fn dependency_mask(self) -> super::ThemeDependencyMask {
        use super::ThemeDependencyMask;
        match self {
            Self::Space(_)
            | Self::Border(_)
            | Self::Radius(_)
            | Self::Control(_)
            | Self::ControlPadding(_)
            | Self::PanelPaddingX => ThemeDependencyMask::METRICS,
            Self::Type(_) | Self::Line(_) => ThemeDependencyMask::TYPOGRAPHY_LAYOUT,
            Self::Weight(_) => ThemeDependencyMask::TYPOGRAPHY_SHAPE,
            Self::MenuSurfacePadding | Self::MenuItemGap => {
                ThemeDependencyMask::METRICS.union(ThemeDependencyMask::RECIPE_MENU)
            }
        }
    }
}
/// A linear combination of theme tokens and a logical-pixel offset.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ThemeExpr {
    pub constant: f32,
    pub terms: Vec<(ThemeToken, f32)>,
}
impl ThemeExpr {
    pub fn token(token: ThemeToken) -> Self {
        Self {
            constant: 0.0,
            terms: vec![(token, 1.0)],
        }
    }
    pub fn px(value: f32) -> Self {
        Self {
            constant: value,
            terms: Vec::new(),
        }
    }
    pub fn scaled(mut self, scale: f32) -> Self {
        self.constant *= scale;
        for (_, coefficient) in &mut self.terms {
            *coefficient *= scale;
        }
        self
    }
    pub fn plus(mut self, other: Self) -> Self {
        self.constant += other.constant;
        self.terms.extend(other.terms);
        self
    }
    pub fn offset(mut self, value: f32) -> Self {
        self.constant += value;
        self
    }
    pub fn resolve(&self, theme: &CompiledTheme) -> f32 {
        self.constant
            + self
                .terms
                .iter()
                .map(|(token, coefficient)| token.resolve(theme) * coefficient)
                .sum::<f32>()
    }

    pub fn dependency_mask(&self) -> super::ThemeDependencyMask {
        let mut mask = super::ThemeDependencyMask::NONE;
        for (token, _) in &self.terms {
            mask = mask.union(token.dependency_mask());
        }
        mask
    }
}
impl From<ThemeToken> for ThemeExpr {
    fn from(token: ThemeToken) -> Self {
        Self::token(token)
    }
}
/// The layout fields a theme expression can drive, one row each: the
/// property's name, the field holding its expression, and how the resolved
/// pixels land in a [`LayoutStyle`]. [`ThemeProperty`], [`ThemeLayout`]'s
/// fields and its `set`, `is_empty`, `apply` and `dependency_mask` are all
/// generated from this table, so a property is added in one place.
macro_rules! theme_layout_properties {
    ($($variant:ident, $field:ident => |$layout:ident, $value:ident| $write:expr;)+) => {
        /// Layout fields accepting theme expressions, shared by Rust and compiled CSS.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum ThemeProperty {
            $($variant,)+
        }

        /// Unresolved layout expressions. Literal CSS declarations clear their matching
        /// expression, preserving cascade and responsive override precedence.
        #[derive(Debug, Clone, Default, PartialEq)]
        pub struct ThemeLayout {
            $(pub $field: Option<ThemeExpr>,)+
            /// The margin a scroll container's bar runs in
            /// ([`crate::ScrollbarSkin::room`]), resolved onto the node's skin.
            pub scrollbar_room: Option<ThemeExpr>,
        }

        impl ThemeLayout {
            pub fn set(&mut self, property: ThemeProperty, value: Option<ThemeExpr>) {
                match property {
                    $(ThemeProperty::$variant => self.$field = value,)+
                }
            }

            /// Every expression the block holds, the scrollbar room last.
            fn expressions(&self) -> impl Iterator<Item = &ThemeExpr> {
                [$(self.$field.as_ref(),)+ self.scrollbar_room.as_ref()]
                    .into_iter()
                    .flatten()
            }

            /// Resolve onto a copy of the authored layout. Expressions stay in the
            /// authored model so later theme installs can resolve them again.
            pub fn apply(&self, layout: &mut LayoutStyle, theme: &CompiledTheme) {
                $(if let Some(expr) = &self.$field {
                    let $layout = &mut *layout;
                    let $value = expr.resolve(theme);
                    $write;
                })+
                if let Some(expr) = &self.scrollbar_room {
                    let value = expr.resolve(theme);
                        let skin = layout.paint.scrollbar.unwrap_or_default();
                        layout.paint.scrollbar = Some(crate::ScrollbarSkin {
                            room: Some(value),
                            ..skin
                        });
                }
            }
        }
    };
}

theme_layout_properties! {
    Gap, gap => |layout, value| layout.gap = Some(LengthSpec::Px(value));
    RowGap, row_gap => |layout, value| layout.row_gap = Some(LengthSpec::Px(value));
    ColumnGap, column_gap => |layout, value| layout.column_gap = Some(LengthSpec::Px(value));
    Padding, padding => |layout, value| layout.padding = Some(LengthSpec::Px(value));
    PaddingTop, padding_top => |layout, value| layout.padding_top = Some(LengthSpec::Px(value));
    PaddingRight, padding_right => |layout, value| layout.padding_right = Some(LengthSpec::Px(value));
    PaddingBottom, padding_bottom => |layout, value| layout.padding_bottom = Some(LengthSpec::Px(value));
    PaddingLeft, padding_left => |layout, value| layout.padding_left = Some(LengthSpec::Px(value));
    Margin, margin => |layout, value| layout.margin = Some(LengthSpec::Px(value));
    MarginTop, margin_top => |layout, value| layout.margin_top = Some(LengthSpec::Px(value));
    MarginRight, margin_right => |layout, value| layout.margin_right = Some(LengthSpec::Px(value));
    MarginBottom, margin_bottom => |layout, value| layout.margin_bottom = Some(LengthSpec::Px(value));
    MarginLeft, margin_left => |layout, value| layout.margin_left = Some(LengthSpec::Px(value));
    OffsetTop, offset_top => |layout, value| layout.offset_top = Some(LengthSpec::Px(value));
    OffsetRight, offset_right => |layout, value| layout.offset_right = Some(LengthSpec::Px(value));
    OffsetBottom, offset_bottom => |layout, value| layout.offset_bottom = Some(LengthSpec::Px(value));
    OffsetLeft, offset_left => |layout, value| layout.offset_left = Some(LengthSpec::Px(value));
    Width, width => |layout, value| layout.width = Some(LengthSpec::Px(value));
    Height, height => |layout, value| layout.height = Some(LengthSpec::Px(value));
    MinWidth, min_width => |layout, value| layout.min_width = Some(LengthSpec::Px(value));
    MaxWidth, max_width => |layout, value| layout.max_width = Some(LengthSpec::Px(value));
    MinHeight, min_height => |layout, value| layout.min_height = Some(LengthSpec::Px(value));
    MaxHeight, max_height => |layout, value| layout.max_height = Some(LengthSpec::Px(value));
    FlexBasis, flex_basis => |layout, value| layout.flex_basis = Some(LengthSpec::Px(value));
    FontSize, font_size => |layout, value| layout.font_size = Some(value);
    FontWeight, font_weight => |layout, value| layout.font_weight = Some(value.round().clamp(1.0, 1000.0) as u16);
    LineHeight, line_height => |layout, value| layout.line_height = Some(LineHeightSpec::Absolute(value));
    LetterSpacing, letter_spacing => |layout, value| layout.text_ext.letter_spacing = Some(value);
    BorderWidth, border_width => |layout, value| layout.border_width = Some(value);
    BorderTopWidth, border_top_width => |layout, value| layout.border_sides.top_width = Some(value);
    BorderRightWidth, border_right_width => |layout, value| layout.border_sides.right_width = Some(value);
    BorderBottomWidth, border_bottom_width => |layout, value| layout.border_sides.bottom_width = Some(value);
    BorderLeftWidth, border_left_width => |layout, value| layout.border_sides.left_width = Some(value);
    BorderRadius, border_radius => |layout, value| {
        layout.border_radius = Some(value);
        layout.paint.border_radii = Some([LengthSpec::Px(value); 4]);
    };
}

impl ThemeLayout {
    /// Standard control typography selected by its size step.
    pub fn control_typography(&mut self, size: crate::ControlSize) {
        self.font_size = Some(
            ThemeToken::Type(match size {
                crate::ControlSize::Small => TypeRole::Meta,
                crate::ControlSize::Medium => TypeRole::Body,
                crate::ControlSize::Large => TypeRole::Section,
            })
            .into(),
        );
        self.line_height = Some(
            ThemeToken::Line(match size {
                crate::ControlSize::Small | crate::ControlSize::Medium => LineRole::Line,
                crate::ControlSize::Large => LineRole::Tall,
            })
            .into(),
        );
    }
    pub fn is_empty(&self) -> bool {
        self.expressions().next().is_none()
    }

    /// Theme dependency categories touched by any bound expression in this block.
    pub fn dependency_mask(&self) -> super::ThemeDependencyMask {
        let mut mask = super::ThemeDependencyMask::NONE;
        for expr in self.expressions() {
            mask = mask.union(expr.dependency_mask());
        }
        if self.scrollbar_room.is_some() {
            mask = mask.union(super::ThemeDependencyMask::RECIPE_SCROLLBAR);
        }
        mask
    }
}

crate::shared::shared_default!(ThemeLayout);
