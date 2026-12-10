//! Joining a value compiled against the light scheme with the same value
//! compiled against the dark one.
//!
//! A stylesheet's custom properties may differ by scheme, so a declaration
//! that reads one compiles to two values. Where the two differ only in
//! their colours, each colour becomes [`PaintColor::light_dark`] and the
//! runtime picks by scheme; where they differ in anything else there is no
//! value that is both, and the light one stands.

use crate::{
    BackgroundImage, BoxShadowSpec, ColorFilter, CssGradient, PaintColor, StyleOp, TextShadowSpec,
    TextStrokeSpec,
};

/// A value that can hold a light and a dark colour at once.
pub trait SchemePair: Sized {
    /// `light` and `dark` as one value, or `light` when they differ in more
    /// than colour.
    fn scheme_pair(light: Self, dark: Self) -> Self;
}

impl SchemePair for PaintColor {
    fn scheme_pair(light: Self, dark: Self) -> Self {
        Self::light_dark(light, dark)
    }
}

impl<T: SchemePair> SchemePair for Option<T> {
    fn scheme_pair(light: Self, dark: Self) -> Self {
        match (light, dark) {
            (Some(light), Some(dark)) => Some(T::scheme_pair(light, dark)),
            (light, _) => light,
        }
    }
}

impl<T: SchemePair> SchemePair for Vec<T> {
    fn scheme_pair(light: Self, dark: Self) -> Self {
        if light.len() != dark.len() {
            return light;
        }
        light
            .into_iter()
            .zip(dark)
            .map(|(light, dark)| T::scheme_pair(light, dark))
            .collect()
    }
}

/// A struct whose one colour field is the only thing a scheme may change.
macro_rules! pair_by_color {
    ($($ty:ty),+ $(,)?) => {$(
        impl SchemePair for $ty {
            fn scheme_pair(mut light: Self, dark: Self) -> Self {
                let own = light.color;
                light.color = dark.color;
                let same_but_color = light == dark;
                light.color = if same_but_color {
                    SchemePair::scheme_pair(own, dark.color)
                } else {
                    own
                };
                light
            }
        }
    )+};
}

pair_by_color!(
    BoxShadowSpec,
    TextShadowSpec,
    TextStrokeSpec,
    crate::FilterDropShadow,
);

impl SchemePair for CssGradient {
    fn scheme_pair(mut light: Self, dark: Self) -> Self {
        if light.stops().len() != dark.stops().len() {
            return light;
        }
        let mut probe = light.clone();
        for (stop, dark) in probe.stops_mut().iter_mut().zip(dark.stops()) {
            stop.color = dark.color;
        }
        if probe != dark {
            return light;
        }
        for (stop, dark) in light.stops_mut().iter_mut().zip(dark.stops()) {
            stop.color = PaintColor::light_dark(stop.color, dark.color);
        }
        light
    }
}

impl SchemePair for BackgroundImage {
    fn scheme_pair(light: Self, dark: Self) -> Self {
        match (light, dark) {
            (Self::Gradient(light), Self::Gradient(dark)) => {
                Self::Gradient(CssGradient::scheme_pair(light, dark))
            }
            (light, _) => light,
        }
    }
}

impl SchemePair for ColorFilter {
    fn scheme_pair(mut light: Self, dark: Self) -> Self {
        let own = light.drop_shadow;
        light.drop_shadow = dark.drop_shadow;
        let same_but_shadow = light == dark;
        light.drop_shadow = if same_but_shadow {
            SchemePair::scheme_pair(own, dark.drop_shadow)
        } else {
            own
        };
        light
    }
}

impl SchemePair for StyleOp {
    fn scheme_pair(light: Self, dark: Self) -> Self {
        macro_rules! pair {
            ($($variant:ident),+ $(,)?) => {
                match (light, dark) {
                    $((Self::$variant(light), Self::$variant(dark)) => {
                        Self::$variant(SchemePair::scheme_pair(light, dark))
                    })+
                    (light, _) => light,
                }
            };
        }
        // The ops whose colours the runtime resolves by scheme: the paint
        // colour slots and what `PaintStyle::resolve_theme` walks. An op
        // added here without that support would keep an unresolved pair.
        pair!(
            Color,
            Background,
            BorderColor,
            BorderTopColor,
            BorderRightColor,
            BorderBottomColor,
            BorderLeftColor,
            OutlineColor,
            SelectionBackground,
            SelectionColor,
            BoxShadows,
            TextShadows,
            TextStroke,
            BackgroundLayers,
            Filter,
        )
    }
}

/// The ops of one declaration block compiled against both schemes, joined.
/// Blocks that compiled to different shapes keep the light ops.
pub fn pair_style_ops(light: Vec<StyleOp>, dark: Vec<StyleOp>) -> Vec<StyleOp> {
    if light.len() != dark.len() || light == dark {
        return light;
    }
    light
        .into_iter()
        .zip(dark)
        .map(|(light, dark)| StyleOp::scheme_pair(light, dark))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rgb(r: f32) -> PaintColor {
        PaintColor::srgb([r, 0.0, 0.0, 1.0])
    }

    fn shadow(blur: f32, color: PaintColor) -> BoxShadowSpec {
        BoxShadowSpec {
            offset_x: 0.0,
            offset_y: 2.0,
            blur_radius: blur,
            spread_radius: 0.0,
            color,
            inset: false,
        }
    }

    #[test]
    fn nested_colours_pair_and_other_differences_keep_light() {
        let paired = pair_style_ops(
            vec![
                StyleOp::Color(Some(rgb(0.1))),
                StyleOp::BoxShadows(vec![shadow(4.0, rgb(0.2))]),
                StyleOp::Opacity(Some(0.5)),
            ],
            vec![
                StyleOp::Color(Some(rgb(0.9))),
                StyleOp::BoxShadows(vec![shadow(4.0, rgb(0.8))]),
                StyleOp::Opacity(Some(0.5)),
            ],
        );
        assert_eq!(
            paired,
            vec![
                StyleOp::Color(Some(PaintColor::light_dark(rgb(0.1), rgb(0.9)))),
                StyleOp::BoxShadows(vec![shadow(
                    4.0,
                    PaintColor::light_dark(rgb(0.2), rgb(0.8))
                )]),
                StyleOp::Opacity(Some(0.5)),
            ]
        );

        // A shadow that also changes shape has no single value for both.
        let light = vec![StyleOp::BoxShadows(vec![shadow(4.0, rgb(0.2))])];
        let dark = vec![StyleOp::BoxShadows(vec![shadow(9.0, rgb(0.8))])];
        assert_eq!(pair_style_ops(light.clone(), dark), light);
    }
}
