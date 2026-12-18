//! What the container asks of a layout. Not style, and not device pixels
//! policy — see [`TextScale`] for where the device scale stops.

use nana_ui_core::{
    DirSpec, HyphensSpec, LineBreakSpec, TextAlignSpec, TextAutospaceSpec, TextJustifySpec,
    TextOrientationSpec, TextSpacingTrimSpec, TextWrapBreak, TextWrapStyleSpec, WordBreakSpec,
    WritingModeSpec,
};
#[cfg(any(test, feature = "parity"))]
use serde::{Deserialize, Serialize};

/// Fractional device scale applied to text.
///
/// A [`TextLayout`](crate::TextLayout) is reported in **physical** px, i.e.
/// logical px multiplied by this. Physical-pixel *snapping* of glyph origins is
/// a painter decision and is deliberately absent from this IR.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "parity"), derive(Serialize, Deserialize))]
pub struct TextScale {
    pub px_per_logical: f32,
}

impl Default for TextScale {
    fn default() -> Self {
        Self {
            px_per_logical: 1.0,
        }
    }
}

/// Container constraints for one layout.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "parity"), derive(Serialize, Deserialize))]
pub struct TextConstraints {
    /// The physical box width, in logical px — also in a vertical writing
    /// mode, where it bounds how many columns stack rather than how long a
    /// line grows. See [`Self::inline_budget_px`].
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub max_width_px: Option<f32>,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub max_height_px: Option<f32>,
    /// `None` disables wrapping outright; `Some(_)` picks the algorithm.
    ///
    /// One field rather than today's `wrap: bool` plus a separate break mode,
    /// which can disagree with each other.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub wrap: Option<TextWrapBreak>,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub word_break: WordBreakSpec,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub line_break: LineBreakSpec,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub hyphens: HyphensSpec,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub max_lines: Option<u16>,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub ellipsis: bool,
    /// Keep explicit `\n` as line breaks instead of collapsing them.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub preserve_lines: bool,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub base_direction: DirSpec,
    /// Inline alignment of each line inside the inline budget
    /// ([`Self::inline_budget_px`]).
    ///
    /// `Start` / `End` are logical and follow [`Self::base_direction`];
    /// `Left` / `Right` are physical. With no `max_width_px` there is no box to
    /// align in, so every keyword lays the line out at the origin.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub align: TextAlignSpec,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub writing_mode: WritingModeSpec,
    /// How a vertical line sets its glyphs (#59). Ignored in `horizontal-tb`.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub text_orientation: TextOrientationSpec,
    /// Tab expansion in spaces. Explicit because an unstated tab width is just
    /// whichever default the backend happens to carry.
    #[cfg_attr(any(test, feature = "parity"), serde(default = "default_tab_width"))]
    pub tab_width: u8,
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub scale: TextScale,
    /// How much of fullwidth CJK punctuation's blank half a line keeps
    /// (CSS `text-spacing-trim`). The caller resolves the language default.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub spacing_trim: TextSpacingTrimSpec,
    /// Whether ideographs and Latin letters or digits written against each
    /// other get a gap (CSS `text-autospace`).
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub autospace: TextAutospaceSpec,
    /// Where a justified line (`align: Justify`) puts its slack.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub justify: TextJustifySpec,
    /// `Pretty` lets a paragraph look ahead a bounded number of lines.
    #[cfg_attr(any(test, feature = "parity"), serde(default))]
    pub wrap_style: TextWrapStyleSpec,
}

const fn default_tab_width() -> u8 {
    8
}

impl Default for TextConstraints {
    fn default() -> Self {
        Self {
            max_width_px: None,
            max_height_px: None,
            wrap: None,
            word_break: WordBreakSpec::default(),
            line_break: LineBreakSpec::default(),
            hyphens: HyphensSpec::default(),
            max_lines: None,
            ellipsis: false,
            preserve_lines: false,
            base_direction: DirSpec::default(),
            align: TextAlignSpec::default(),
            writing_mode: WritingModeSpec::default(),
            text_orientation: TextOrientationSpec::default(),
            // Not `u8::default()`. A zero tab width is not a tab width.
            tab_width: default_tab_width(),
            scale: TextScale::default(),
            spacing_trim: TextSpacingTrimSpec::SpaceAll,
            autospace: TextAutospaceSpec::NoAutospace,
            justify: TextJustifySpec::Auto,
            wrap_style: TextWrapStyleSpec::Auto,
        }
    }
}

impl TextConstraints {
    pub fn wraps(&self) -> bool {
        self.wrap.is_some()
    }

    /// True when the caller asked for a vertical writing mode, which every
    /// kind of text honours — editable text included (#59).
    pub fn wants_vertical_writing(&self) -> bool {
        self.writing_mode.is_vertical()
    }

    /// The budget a line may grow to along its own direction, in logical px:
    /// the box's width for horizontal lines, its height for vertical ones.
    ///
    /// [`Self::max_width_px`] and [`Self::max_height_px`] are always the
    /// **physical** box, whatever the writing mode; this and
    /// [`Self::block_budget_px`] are where they turn into line and stacking
    /// budgets, so no caller has to swap them by hand.
    pub fn inline_budget_px(&self, vertical: bool) -> Option<f32> {
        if vertical {
            self.max_height_px
        } else {
            self.max_width_px
        }
    }

    /// The budget lines may stack to, in logical px. See
    /// [`Self::inline_budget_px`].
    pub fn block_budget_px(&self, vertical: bool) -> Option<f32> {
        if vertical {
            self.max_width_px
        } else {
            self.max_height_px
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_defaulted_constraint_does_not_wrap_and_keeps_the_declared_tab_width() {
        let parsed: TextConstraints = serde_json::from_str("{}").expect("empty object is valid");
        assert_eq!(
            parsed,
            TextConstraints::default(),
            "serde defaults and Default must not drift apart"
        );
        assert!(!parsed.wraps());
        assert_eq!(parsed.tab_width, 8, "an omitted tab width is 8, not 0");
        assert_eq!(parsed.scale.px_per_logical, 1.0);
        assert_eq!(parsed.align, TextAlignSpec::Start);
        assert!(!parsed.wants_vertical_writing());
    }
}
