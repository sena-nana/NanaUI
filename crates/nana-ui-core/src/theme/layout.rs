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
    /// Panel/card horizontal inset resolved via [`super::SurfacePadding::resolve_x`].
    SurfacePaddingX(super::SurfacePadding),
    /// Panel/card vertical inset resolved via [`super::SurfacePadding::resolve_y`].
    SurfacePaddingY(super::SurfacePadding),
    /// Square min box resolved via [`super::SquareSize::resolve`].
    Square(super::SquareSize),
    /// Component shape tier resolved via `ShapeRecipe::resolve`.
    Shape(super::ShapeRole),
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
            Self::SurfacePaddingX(padding) => padding.resolve_x(theme.metrics()),
            Self::SurfacePaddingY(padding) => padding.resolve_y(theme.metrics()).unwrap_or(0.0),
            Self::Square(size) => size.resolve(theme.metrics()),
            Self::Shape(role) => theme.recipes().shape().resolve(role, theme.metrics()),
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
            | Self::PanelPaddingX
            | Self::SurfacePaddingX(_)
            | Self::SurfacePaddingY(_)
            | Self::Square(_) => ThemeDependencyMask::METRICS,
            Self::Shape(_) => ThemeDependencyMask::METRICS.union(ThemeDependencyMask::RECIPE_SHAPE),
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

    /// Extract the single bare [`ThemeToken`] when this expression is an unscaled,
    /// zero-offset token reference (`ThemeExpr::token(tok)`).
    pub fn single_token(&self) -> Option<ThemeToken> {
        if self.constant == 0.0
            && let [(token, coeff)] = self.terms.as_slice()
            && *coeff == 1.0
        {
            Some(*token)
        } else {
            None
        }
    }

    fn has_control_token(&self) -> bool {
        matches!(self.single_token(), Some(ThemeToken::Control(_)))
    }

    fn has_square_token(&self) -> bool {
        matches!(self.single_token(), Some(ThemeToken::Square(_)))
    }

    fn has_surface_padding_token(&self) -> bool {
        matches!(
            self.single_token(),
            Some(ThemeToken::SurfacePaddingX(_) | ThemeToken::SurfacePaddingY(_))
        )
    }
}
impl From<ThemeToken> for ThemeExpr {
    fn from(token: ThemeToken) -> Self {
        Self::token(token)
    }
}
/// A step on one of the theme's scales stands for its token wherever a theme
/// value is asked for.
macro_rules! steps_are_tokens {
    ($($step:ty => $token:ident),+ $(,)?) => {$(
        impl From<$step> for ThemeToken {
            fn from(step: $step) -> Self {
                Self::$token(step)
            }
        }
        impl From<$step> for ThemeExpr {
            fn from(step: $step) -> Self {
                Self::token(ThemeToken::$token(step))
            }
        }
    )+};
}
steps_are_tokens! {
    SpacingStep => Space,
    TypeRole => Type,
    TextWeight => Weight,
    LineRole => Line,
    BorderWidth => Border,
    RadiusTier => Radius,
    crate::ControlSize => Control,
    crate::ControlPadding => ControlPadding,
    super::SquareSize => Square,
    super::ShapeRole => Shape,
}
/// The layout fields a theme expression can drive, one row each: the
/// property's name, the field holding its expression, and how the resolved
/// pixels land in a [`LayoutStyle`]. [`ThemeProperty`], [`ThemeLayout`]'s
/// fields and its `set`, `is_empty`, `apply` and `dependency_mask` are all
/// generated from this table, so a property is added in one place.
macro_rules! theme_layout_properties {
    ($($variant:ident, $field:ident, $over:ident => $has_number:expr => |$layout:ident, $value:ident, $expr:ident, $aw:ident, $ah:ident| $write:expr;)+) => {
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

            /// Every slot in definition order (including `None`), plus `scrollbar_room`.
            pub fn visit_slots(&self, mut visit: impl FnMut(Option<&ThemeExpr>)) {
                $(visit(self.$field.as_ref());)+
                visit(self.scrollbar_room.as_ref());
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
                let authored_width = layout.width.is_some_and(LengthSpec::is_definite_declared);
                let authored_height = layout.height.is_some_and(LengthSpec::is_definite_declared);
                $(if let Some($expr) = &self.$field {
                    let $layout = &mut *layout;
                    let $value = $expr.resolve(theme);
                    let ($aw, $ah) = (authored_width, authored_height);
                    let _ = ($aw, $ah);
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

            /// Clear each theme expression on `self` whose target layout field
            /// `over` writes as a literal number without an expression of its own.
            pub fn clear_over_numbers(&mut self, over: &LayoutStyle) {
                $(
                    let $over = over;
                    if ($has_number) && over.theme.$field.is_none() && self.$field.is_some() {
                        self.$field = None;
                    }
                )+
                if over.paint.scrollbar.as_ref().is_some_and(|s| s.room.is_some())
                    && over.theme.scrollbar_room.is_none()
                {
                    self.scrollbar_room = None;
                }
                if over.padding.is_some() && over.theme.padding.is_none() {
                    if over.theme.padding_top.is_none() {
                        self.padding_top = None;
                    }
                    if over.theme.padding_right.is_none() {
                        self.padding_right = None;
                    }
                    if over.theme.padding_bottom.is_none() {
                        self.padding_bottom = None;
                    }
                    if over.theme.padding_left.is_none() {
                        self.padding_left = None;
                    }
                }
                if over.margin.is_some() && over.theme.margin.is_none() {
                    if over.theme.margin_top.is_none() {
                        self.margin_top = None;
                    }
                    if over.theme.margin_right.is_none() {
                        self.margin_right = None;
                    }
                    if over.theme.margin_bottom.is_none() {
                        self.margin_bottom = None;
                    }
                    if over.theme.margin_left.is_none() {
                        self.margin_left = None;
                    }
                }
                if (over.border_radius.is_some() || over.paint.border_radii.is_some())
                    && over.theme.border_radius.is_none()
                {
                    if over.theme.border_radius.is_none() {
                        self.border_radius = None;
                    }
                    if over.theme.border_top_left_radius.is_none() {
                        self.border_top_left_radius = None;
                    }
                    if over.theme.border_top_right_radius.is_none() {
                        self.border_top_right_radius = None;
                    }
                    if over.theme.border_bottom_right_radius.is_none() {
                        self.border_bottom_right_radius = None;
                    }
                    if over.theme.border_bottom_left_radius.is_none() {
                        self.border_bottom_left_radius = None;
                    }
                }
            }
        }
    };
}

fn write_corner_radius(layout: &mut LayoutStyle, index: usize, value: f32) {
    let mut corners = layout
        .paint
        .border_radii
        .unwrap_or([LengthSpec::Px(layout.border_radius.unwrap_or(0.0).max(0.0)); 4]);
    corners[index] = LengthSpec::Px(value);
    layout.paint.border_radii = Some(corners);
}

theme_layout_properties! {
    Gap, gap, over => over.gap.is_some() => |layout, value, _expr, _aw, _ah| layout.gap = Some(LengthSpec::Px(value));
    RowGap, row_gap, over => over.row_gap.is_some() => |layout, value, _expr, _aw, _ah| layout.row_gap = Some(LengthSpec::Px(value));
    ColumnGap, column_gap, over => over.column_gap.is_some() => |layout, value, _expr, _aw, _ah| layout.column_gap = Some(LengthSpec::Px(value));
    Padding, padding, over => over.padding.is_some() => |layout, value, _expr, _aw, _ah| layout.padding = Some(LengthSpec::Px(value));
    PaddingTop, padding_top, over => over.padding_top.is_some() => |layout, value, expr, _aw, _ah| {
        if expr.has_surface_padding_token() {
            if layout.padding.is_none() {
                layout.padding_top.get_or_insert(LengthSpec::Px(value));
            }
        } else {
            layout.padding_top = Some(LengthSpec::Px(value));
        }
    };
    PaddingRight, padding_right, over => over.padding_right.is_some() => |layout, value, expr, _aw, _ah| {
        if expr.has_surface_padding_token() {
            if layout.padding.is_none() {
                layout.padding_right.get_or_insert(LengthSpec::Px(value));
            }
        } else {
            layout.padding_right = Some(LengthSpec::Px(value));
        }
    };
    PaddingBottom, padding_bottom, over => over.padding_bottom.is_some() => |layout, value, expr, _aw, _ah| {
        if expr.has_surface_padding_token() {
            if layout.padding.is_none() {
                layout.padding_bottom.get_or_insert(LengthSpec::Px(value));
            }
        } else {
            layout.padding_bottom = Some(LengthSpec::Px(value));
        }
    };
    PaddingLeft, padding_left, over => over.padding_left.is_some() => |layout, value, expr, _aw, _ah| {
        if expr.has_surface_padding_token() {
            if layout.padding.is_none() {
                layout.padding_left.get_or_insert(LengthSpec::Px(value));
            }
        } else {
            layout.padding_left = Some(LengthSpec::Px(value));
        }
    };
    Margin, margin, over => over.margin.is_some() => |layout, value, _expr, _aw, _ah| layout.margin = Some(LengthSpec::Px(value));
    MarginTop, margin_top, over => over.margin_top.is_some() => |layout, value, _expr, _aw, _ah| layout.margin_top = Some(LengthSpec::Px(value));
    MarginRight, margin_right, over => over.margin_right.is_some() => |layout, value, _expr, _aw, _ah| layout.margin_right = Some(LengthSpec::Px(value));
    MarginBottom, margin_bottom, over => over.margin_bottom.is_some() => |layout, value, _expr, _aw, _ah| layout.margin_bottom = Some(LengthSpec::Px(value));
    MarginLeft, margin_left, over => over.margin_left.is_some() => |layout, value, _expr, _aw, _ah| layout.margin_left = Some(LengthSpec::Px(value));
    OffsetTop, offset_top, over => over.offset_top.is_some() => |layout, value, _expr, _aw, _ah| layout.offset_top = Some(LengthSpec::Px(value));
    OffsetRight, offset_right, over => over.offset_right.is_some() => |layout, value, _expr, _aw, _ah| layout.offset_right = Some(LengthSpec::Px(value));
    OffsetBottom, offset_bottom, over => over.offset_bottom.is_some() => |layout, value, _expr, _aw, _ah| layout.offset_bottom = Some(LengthSpec::Px(value));
    OffsetLeft, offset_left, over => over.offset_left.is_some() => |layout, value, _expr, _aw, _ah| layout.offset_left = Some(LengthSpec::Px(value));
    Width, width, over => over.width.is_some() => |layout, value, _expr, _aw, _ah| layout.width = Some(LengthSpec::Px(value));
    Height, height, over => over.height.is_some() => |layout, value, expr, _aw, _ah| {
        layout.height = Some(LengthSpec::Px(value));
        if expr.has_control_token()
            && layout.width.is_none()
            && let Some(ratio) = layout.aspect_ratio
            && ratio.is_finite()
            && ratio > 0.0
        {
            layout.width = Some(LengthSpec::Px(value * ratio));
        }
    };
    MinWidth, min_width, over => over.min_width.is_some() => |layout, value, expr, authored_width, _ah| {
        if !(expr.has_square_token() && authored_width) {
            layout.min_width = Some(LengthSpec::Px(value));
        }
    };
    MaxWidth, max_width, over => over.max_width.is_some() => |layout, value, _expr, _aw, _ah| layout.max_width = Some(LengthSpec::Px(value));
    MinHeight, min_height, over => over.min_height.is_some() => |layout, value, expr, _aw, authored_height| {
        if !(expr.has_square_token() && authored_height) {
            layout.min_height = Some(LengthSpec::Px(value));
        }
    };
    MaxHeight, max_height, over => over.max_height.is_some() => |layout, value, _expr, _aw, _ah| layout.max_height = Some(LengthSpec::Px(value));
    FlexBasis, flex_basis, over => over.flex_basis.is_some() => |layout, value, _expr, _aw, _ah| layout.flex_basis = Some(LengthSpec::Px(value));
    FontSize, font_size, over => over.font_size.is_some() => |layout, value, _expr, _aw, _ah| layout.font_size = Some(value);
    FontWeight, font_weight, over => over.font_weight.is_some() => |layout, value, _expr, _aw, _ah| layout.font_weight = Some(value.round().clamp(1.0, 1000.0) as u16);
    LineHeight, line_height, over => over.line_height.is_some() => |layout, value, _expr, _aw, _ah| layout.line_height = Some(LineHeightSpec::Absolute(value));
    LetterSpacing, letter_spacing, over => over.text_ext.letter_spacing.is_some() => |layout, value, _expr, _aw, _ah| layout.text_ext.letter_spacing = Some(value);
    BorderWidth, border_width, over => over.border_width.is_some() => |layout, value, _expr, _aw, _ah| layout.border_width = Some(value);
    BorderTopWidth, border_top_width, over => over.border_sides.top_width.is_some() => |layout, value, _expr, _aw, _ah| layout.border_sides.top_width = Some(value);
    BorderRightWidth, border_right_width, over => over.border_sides.right_width.is_some() => |layout, value, _expr, _aw, _ah| layout.border_sides.right_width = Some(value);
    BorderBottomWidth, border_bottom_width, over => over.border_sides.bottom_width.is_some() => |layout, value, _expr, _aw, _ah| layout.border_sides.bottom_width = Some(value);
    BorderLeftWidth, border_left_width, over => over.border_sides.left_width.is_some() => |layout, value, _expr, _aw, _ah| layout.border_sides.left_width = Some(value);
    BorderRadius, border_radius, over => over.border_radius.is_some() => |layout, value, _expr, _aw, _ah| {
        layout.border_radius = Some(value);
        layout.paint.border_radii = Some([LengthSpec::Px(value); 4]);
    };
    BorderTopLeftRadius, border_top_left_radius, over => over.paint.border_radii.is_some() => |layout, value, _expr, _aw, _ah| write_corner_radius(layout, 0, value);
    BorderTopRightRadius, border_top_right_radius, over => over.paint.border_radii.is_some() => |layout, value, _expr, _aw, _ah| write_corner_radius(layout, 1, value);
    BorderBottomRightRadius, border_bottom_right_radius, over => over.paint.border_radii.is_some() => |layout, value, _expr, _aw, _ah| write_corner_radius(layout, 2, value);
    BorderBottomLeftRadius, border_bottom_left_radius, over => over.paint.border_radii.is_some() => |layout, value, _expr, _aw, _ah| write_corner_radius(layout, 3, value);
}

impl ThemeProperty {
    /// The padding of one side.
    pub const fn padding(edge: crate::PhysicalEdge) -> Self {
        match edge {
            crate::PhysicalEdge::Top => Self::PaddingTop,
            crate::PhysicalEdge::Right => Self::PaddingRight,
            crate::PhysicalEdge::Bottom => Self::PaddingBottom,
            crate::PhysicalEdge::Left => Self::PaddingLeft,
        }
    }

    /// The margin of one side.
    pub const fn margin(edge: crate::PhysicalEdge) -> Self {
        match edge {
            crate::PhysicalEdge::Top => Self::MarginTop,
            crate::PhysicalEdge::Right => Self::MarginRight,
            crate::PhysicalEdge::Bottom => Self::MarginBottom,
            crate::PhysicalEdge::Left => Self::MarginLeft,
        }
    }

    /// How far a positioned box stands from one side.
    pub const fn offset(edge: crate::PhysicalEdge) -> Self {
        match edge {
            crate::PhysicalEdge::Top => Self::OffsetTop,
            crate::PhysicalEdge::Right => Self::OffsetRight,
            crate::PhysicalEdge::Bottom => Self::OffsetBottom,
            crate::PhysicalEdge::Left => Self::OffsetLeft,
        }
    }

    /// The border width of one side.
    pub const fn border_width(edge: crate::PhysicalEdge) -> Self {
        match edge {
            crate::PhysicalEdge::Top => Self::BorderTopWidth,
            crate::PhysicalEdge::Right => Self::BorderRightWidth,
            crate::PhysicalEdge::Bottom => Self::BorderBottomWidth,
            crate::PhysicalEdge::Left => Self::BorderLeftWidth,
        }
    }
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

    pub fn has_radius(&self) -> bool {
        self.border_radius.is_some()
            || self.border_top_left_radius.is_some()
            || self.border_top_right_radius.is_some()
            || self.border_bottom_right_radius.is_some()
            || self.border_bottom_left_radius.is_some()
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
