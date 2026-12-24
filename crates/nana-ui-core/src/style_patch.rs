//! Compiled style patches, typed [`StyleOp`] leaves, and direct field setters
//! without runtime JSON.
//!
//! One declarative table ([`define_style_ops!`]) is the single source of truth
//! for both [`StyleOp`] and [`set`]: every leaf path named by
//! [`crate::LayoutStyle::overlay_leaf_paths`] has a matching [`StyleOp`]
//! variant and a matching [`set`] function whose module path mirrors the dotted
//! field path (`theme.gap` -> `set::theme::gap`).

/// Low 59 bits of the active-class mask carry `class_when` booleans; bits
/// `59..64` carry the 5 pseudo-class flags below.
pub const PSEUDO_BIT_SHIFT: u32 = 59;
/// Maximum number of conditional `class_when` classes tracked in one element's
/// `u64` active-class mask before overflowing into pseudo bits.
pub const MAX_CONDITIONAL_CLASSES: usize = PSEUDO_BIT_SHIFT as usize;
pub const PSEUDO_HOVER: u8 = 1 << 0;
pub const PSEUDO_FOCUS: u8 = 1 << 1;
pub const PSEUDO_FOCUS_VISIBLE: u8 = 1 << 2;
pub const PSEUDO_ACTIVE: u8 = 1 << 3;
pub const PSEUDO_SELECTED: u8 = 1 << 4;

/// Compiled animation directive carried by stylesheet animation rules without
/// relying on sentinel track names (`""` / `"none"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimDirective<T> {
    /// Update `play_state` on all previously active animation tracks.
    PlayState(crate::AnimationPlayState),
    /// Clear all previously active animation tracks (`animation-name: none`).
    Clear,
    /// Apply or replace a concrete keyframe track.
    Track(T),
}

/// A compiled rule's field assignments.
#[derive(Clone, Copy)]
pub struct StylePatch {
    apply: fn(&mut crate::LayoutStyle),
}

impl StylePatch {
    pub const fn new(apply: fn(&mut crate::LayoutStyle)) -> Self {
        Self { apply }
    }

    #[inline]
    pub fn apply(&self, layout: &mut crate::LayoutStyle) {
        (self.apply)(layout);
    }
}

/// Dev-only data patch: typed [`StyleOp`] leaf writes.
/// Never constructed in product builds.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HotStylePatch {
    pub ops: Vec<StyleOp>,
}

impl HotStylePatch {
    /// Construct a data patch from typed [`StyleOp`] leaf operations.
    pub fn from_ops(ops: Vec<StyleOp>) -> Self {
        Self { ops }
    }

    pub fn apply(&self, target: &mut crate::LayoutStyle) {
        for op in &self.ops {
            op.apply(target);
        }
    }
}

/// Container-query axis carried by [`HotSheetQuery`] without depending on
/// runtime responsive types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotSheetAxis {
    Inline,
    Block,
    Width,
    Height,
}

/// Container-query guard on a [`HotStyleRule`].
#[derive(Debug, Clone, PartialEq)]
pub struct HotSheetQuery {
    pub name: Option<String>,
    pub axis: HotSheetAxis,
    pub intervals: Vec<(f32, f32)>,
}

impl HotSheetQuery {
    pub fn holds_at(&self, extent: f32) -> bool {
        self.intervals
            .iter()
            .any(|&(lo, hi)| lo <= extent && extent < hi)
    }
}

/// One dev-only hot-reloadable stylesheet rule in cascade order.
#[derive(Debug, Clone, PartialEq)]
pub struct HotStyleRule {
    pub classes: Vec<String>,
    pub pseudo: u8,
    pub patch: HotStylePatch,
    pub query: Option<HotSheetQuery>,
}

/// A view's `<style>` rules as pure data for dev-only `<style>` hot reload.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HotStyleSheet {
    pub rules: Vec<HotStyleRule>,
}

macro_rules! define_style_ops {
    (
        top {
            $([$top_var:ident => $top_field:ident : $top_ty:ty, ($($top_chg:tt)*), $top_sample:expr]),* $(,)?
        }
        groups {
            $(
                group $group:ident : $group_ty:ty, $mode:ident($mode_arg:ident) {
                    fields {
                        $([$g_var:ident => $g_field:ident : $g_ty:ty, ($($g_chg:tt)*), $g_sample:expr]),* $(,)?
                    }
                    nested {
                        $(
                            $sub:ident : $sub_kind:ident $sub_ty:ty, ($($sub_chg:tt)*) {
                                $([$s_var:ident => $s_field:ident : $s_ty:ty, $s_sample:expr]),* $(,)?
                            }
                        )*
                    }
                }
            )*
        }
    ) => {
        /// Exhaustive typed leaf-write operation on [`crate::LayoutStyle`].
        ///
        /// Generated together with [`set`] from one declarative table so the
        /// typed IR and direct compiled setters can never drift.
        #[derive(Debug, Clone, PartialEq)]
        pub enum StyleOp {
            $(
                $top_var($top_ty),
            )*
            $(
                $(
                    $g_var($g_ty),
                )*
                $(
                    $(
                        $s_var($s_ty),
                    )*
                )*
            )*
        }

        /// Total number of writable leaf fields on [`crate::LayoutStyle`]
        /// covered by [`StyleOp`] and [`set`].
        pub const STYLE_OP_COUNT: usize = 0
            $(+ { let _ = stringify!($top_var); 1 })*
            $(
                $(+ { let _ = stringify!($g_var); 1 })*
                $(
                    $(+ { let _ = stringify!($s_var); 1 })*
                )*
            )*;

        const _: () = assert!(
            STYLE_OP_COUNT == crate::LayoutStyle::OVERLAY_LEAVES,
            "StyleOp table must cover every LayoutStyle overlay leaf exhaustively"
        );

        impl StyleOp {
            /// Apply this leaf assignment onto `layout`, preserving `Shared<T>`
            /// copy-on-write so setting an unchanged/default value never
            /// materializes a shared default `Arc`.
            pub fn apply(&self, layout: &mut crate::LayoutStyle) {
                match self {
                    $(
                        Self::$top_var(value) => {
                            layout.$top_field = value.clone();
                        }
                    )*
                    $(
                        $(
                            Self::$g_var(value) => {
                                if layout.$group.$g_field != *value {
                                    layout.$group.$g_field = value.clone();
                                }
                            }
                        )*
                        $(
                            $(
                                Self::$s_var(value) => {
                                    if layout.$group.$sub.$s_field != *value {
                                        layout.$group.$sub.$s_field = value.clone();
                                    }
                                }
                            )*
                        )*
                    )*
                }
            }

            /// Move-apply this leaf assignment onto `layout` without cloning,
            /// preserving `Shared<T>` copy-on-write.
            pub fn apply_into(self, layout: &mut crate::LayoutStyle) {
                match self {
                    $(
                        Self::$top_var(value) => set::$top_field(layout, value),
                    )*
                    $(
                        $(
                            Self::$g_var(value) => set::$group::$g_field(layout, value),
                        )*
                        $(
                            $(
                                Self::$s_var(value) => set::$group::$sub::$s_field(layout, value),
                            )*
                        )*
                    )*
                }
            }

            /// Dotted leaf path matching [`crate::LayoutStyle::overlay_leaf_paths`]
            /// (e.g. `"padding_left"`, `"paint.elevation"`, `"paint.outline.width"`).
            pub const fn field_path(&self) -> &'static str {
                match self {
                    $(
                        Self::$top_var(_) => stringify!($top_field),
                    )*
                    $(
                        $(
                            Self::$g_var(_) => concat!(stringify!($group), ".", stringify!($g_field)),
                        )*
                        $(
                            $(
                                Self::$s_var(_) => concat!(
                                    stringify!($group),
                                    ".",
                                    stringify!($sub),
                                    ".",
                                    stringify!($s_field)
                                ),
                            )*
                        )*
                    )*
                }
            }

            /// Rust setter path relative to [`set`]
            /// (e.g. `"padding_left"`, `"paint::elevation"`, `"paint::outline::width"`).
            pub const fn setter_path(&self) -> &'static str {
                match self {
                    $(
                        Self::$top_var(_) => stringify!($top_field),
                    )*
                    $(
                        $(
                            Self::$g_var(_) => concat!(stringify!($group), "::", stringify!($g_field)),
                        )*
                        $(
                            $(
                                Self::$s_var(_) => concat!(
                                    stringify!($group),
                                    "::",
                                    stringify!($sub),
                                    "::",
                                    stringify!($s_field)
                                ),
                            )*
                        )*
                    )*
                }
            }

            /// Extract a [`StyleOp`] from `layout` for a dotted leaf path named
            /// by [`crate::LayoutStyle::overlay_leaf_paths`].
            #[cfg(any(test, feature = "test-support"))]
            pub fn from_layout_path(layout: &crate::LayoutStyle, path: &str) -> Option<Self> {
                match path {
                    $(
                        stringify!($top_field) => Some(Self::$top_var(layout.$top_field.clone())),
                    )*
                    $(
                        $(
                            concat!(stringify!($group), ".", stringify!($g_field)) => {
                                Some(Self::$g_var(layout.$group.$g_field.clone()))
                            }
                        )*
                        $(
                            $(
                                concat!(
                                    stringify!($group),
                                    ".",
                                    stringify!($sub),
                                    ".",
                                    stringify!($s_field)
                                ) => Some(Self::$s_var(layout.$group.$sub.$s_field.clone())),
                            )*
                        )*
                    )*
                    _ => None,
                }
            }

            /// One populated sample [`StyleOp`] for every variant (count == [`STYLE_OP_COUNT`]).
            ///
            /// Downstream codegen tests iterate this list to compile-check every
            /// [`StyleOp`] variant and referenced core type against `view::__patch`.
            #[cfg(any(test, feature = "test-support"))]
            pub fn all_sample_variants() -> Vec<Self> {
                sample_style_ops()
            }
        }

        /// Returns one populated, non-default sample [`StyleOp`] for every leaf
        /// variant in [`StyleOp`] (`len() == STYLE_OP_COUNT`).
        #[cfg(any(test, feature = "test-support"))]
        pub fn sample_style_ops() -> Vec<StyleOp> {
            vec![
                $(
                    StyleOp::$top_var($top_sample),
                )*
                $(
                    $(
                        StyleOp::$g_var($g_sample),
                    )*
                    $(
                        $(
                            StyleOp::$s_var($s_sample),
                        )*
                    )*
                )*
            ]
        }

        /// Direct leaf setters on [`crate::LayoutStyle`] for compiled style patches.
        ///
        /// Generated from the exact same [`define_style_ops!`] table as [`StyleOp`].
        pub mod set {
            $(
                #[inline]
                pub fn $top_field(layout: &mut crate::LayoutStyle, value: $top_ty) {
                    layout.$top_field = value;
                }
            )*

            $(
                pub mod $group {
                    $(
                        #[inline]
                        pub fn $g_field(layout: &mut crate::LayoutStyle, value: $g_ty) {
                            if layout.$group.$g_field == value {
                                return;
                            }
                            layout.$group.$g_field = value;
                        }
                    )*

                    $(
                        pub mod $sub {
                            $(
                                #[inline]
                                pub fn $s_field(layout: &mut crate::LayoutStyle, value: $s_ty) {
                                    if layout.$group.$sub.$s_field == value {
                                        return;
                                    }
                                    layout.$group.$sub.$s_field = value;
                                }
                            )*
                        }
                    )*
                }
            )*
        }
    };
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn sample_theme_expr() -> crate::ThemeExpr {
    crate::ThemeExpr::token(crate::ThemeToken::Space(crate::SpacingStep::Md))
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn sample_paint_color() -> crate::PaintColor {
    crate::PaintColor::theme_role(crate::SemanticColorRole::Accent)
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn sample_material_ref() -> crate::MaterialRef {
    crate::MaterialRef::new(crate::MaterialProgram::new(
        "fn material(input: MaterialInput) -> vec4<f32> { return input.color; }",
    ))
}

crate::with_layout_schema!(define_style_ops);

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{ElevationRole, LayoutStyle, LengthSpec};

    #[test]
    fn shared_group_noop_clear_does_not_materialize_arc() {
        let mut layout = LayoutStyle::default();
        assert!(layout.theme.is_shared_default());
        set::theme::padding_left(&mut layout, None);
        assert!(layout.theme.is_shared_default());

        set::paint::outline::width(&mut layout, 0.0);
        set::paint::elevation(&mut layout, None);
        assert!(layout.paint.is_shared_default());

        set::paint_colors::color(&mut layout, None);
        set::paint_colors::selection_background(&mut layout, None);
        set::paint_colors::placeholder_color(&mut layout, None);
        assert!(layout.paint_colors.is_shared_default());

        set::transforms::preserve_3d(&mut layout, false);
        set::transforms::backface_visibility(&mut layout, crate::BackfaceVisibility::Visible);
        assert!(layout.transforms.is_shared_default());

        set::logical_edges::padding::inline_start(&mut layout, None);
        assert!(layout.logical_edges.is_shared_default());

        set::text_ext::letter_spacing(&mut layout, None);
        set::text_ext::text_typography::spacing_trim(&mut layout, None);
        assert!(layout.text_ext.is_shared_default());

        set::grid::placement::column_start(&mut layout, crate::GridLine::Auto);
        assert!(layout.grid.is_shared_default());

        set::border_sides::top_width(&mut layout, None);
        assert!(layout.border_sides.is_shared_default());

        set::container::container_type(&mut layout, crate::ContainerType::Normal);
        assert!(layout.container.is_shared_default());

        set::padding_left(&mut layout, Some(LengthSpec::Px(12.0)));
        assert_eq!(layout.padding_left, Some(LengthSpec::Px(12.0)));
    }

    #[test]
    fn style_op_apply_noop_clear_does_not_materialize_shared_arcs() {
        let mut layout = LayoutStyle::default();
        let default = LayoutStyle::default();
        for path in LayoutStyle::overlay_leaf_paths() {
            let op = StyleOp::from_layout_path(&default, &path)
                .unwrap_or_else(|| panic!("missing StyleOp for leaf {path}"));
            op.apply(&mut layout);
        }
        assert!(layout.theme.is_shared_default());
        assert!(layout.paint_colors.is_shared_default());
        assert!(layout.transforms.is_shared_default());
        assert!(layout.logical_edges.is_shared_default());
        assert!(layout.text_ext.is_shared_default());
        assert!(layout.grid.is_shared_default());
        assert!(layout.paint.is_shared_default());
        assert!(layout.border_sides.is_shared_default());
        assert!(layout.container.is_shared_default());
    }

    #[test]
    fn style_op_table_matches_overlay_leaf_paths_one_to_one() {
        let samples = StyleOp::all_sample_variants();
        assert_eq!(samples.len(), STYLE_OP_COUNT);
        assert_eq!(STYLE_OP_COUNT, LayoutStyle::OVERLAY_LEAVES);

        let sample_paths: BTreeSet<&str> = samples.iter().map(StyleOp::field_path).collect();
        let overlay_paths = LayoutStyle::overlay_leaf_paths();
        let overlay_set: BTreeSet<&str> = overlay_paths.iter().map(String::as_str).collect();
        assert_eq!(sample_paths, overlay_set);

        let setter_paths: BTreeSet<&str> = samples.iter().map(StyleOp::setter_path).collect();
        assert_eq!(setter_paths.len(), STYLE_OP_COUNT);
    }

    #[test]
    fn every_sample_style_op_mutates_and_roundtrips_through_layout_style() {
        let default = LayoutStyle::default();
        for op in sample_style_ops() {
            let path = op.field_path();
            let mut via_apply = LayoutStyle::default();
            op.apply(&mut via_apply);
            assert_ne!(
                via_apply, default,
                "sample StyleOp for `{path}` must produce a non-default value"
            );

            let mut via_into = LayoutStyle::default();
            op.clone().apply_into(&mut via_into);
            assert_eq!(
                via_apply, via_into,
                "apply and apply_into diverged for `{path}`"
            );

            let extracted = StyleOp::from_layout_path(&via_apply, path)
                .unwrap_or_else(|| panic!("from_layout_path failed for `{path}`"));
            assert_eq!(extracted, op, "roundtrip mismatch for `{path}`");
        }
    }

    #[test]
    fn elevation_and_pseudo_element_setters_apply_cleanly() {
        let mut layout = LayoutStyle::default();
        set::paint::elevation(&mut layout, Some(ElevationRole::Overlay));
        set::paint_colors::placeholder_color(
            &mut layout,
            Some(crate::PaintColor::srgb([0.2, 0.3, 0.4, 0.9])),
        );
        set::text_ext::placeholder_opacity(&mut layout, Some(0.5));
        set::paint_colors::selection_background(
            &mut layout,
            Some(crate::PaintColor::srgb([0.1, 0.2, 0.9, 0.3])),
        );
        set::paint_colors::selection_color(
            &mut layout,
            Some(crate::PaintColor::srgb([1.0, 1.0, 1.0, 1.0])),
        );
        assert_eq!(layout.paint.elevation, Some(ElevationRole::Overlay));
        assert_eq!(
            layout.paint_colors.placeholder_color,
            Some(crate::PaintColor::srgb([0.2, 0.3, 0.4, 0.9]))
        );
        assert_eq!(layout.text_ext.placeholder_opacity, Some(0.5));
        assert_eq!(
            layout.paint_colors.selection_background,
            Some(crate::PaintColor::srgb([0.1, 0.2, 0.9, 0.3]))
        );
        assert_eq!(
            layout.paint_colors.selection_color,
            Some(crate::PaintColor::srgb([1.0, 1.0, 1.0, 1.0]))
        );
    }

    #[test]
    fn hot_style_patch_applies_typed_ops() {
        let patch = HotStylePatch::from_ops(vec![
            StyleOp::Opacity(Some(0.75)),
            StyleOp::Elevation(Some(ElevationRole::Menu)),
            StyleOp::PaddingLeft(Some(LengthSpec::Px(16.0))),
            StyleOp::Order(5),
        ]);
        let mut target = LayoutStyle::default();
        patch.apply(&mut target);
        assert_eq!(target.opacity, Some(0.75));
        assert_eq!(target.paint.elevation, Some(ElevationRole::Menu));
        assert_eq!(target.padding_left, Some(LengthSpec::Px(16.0)));
        assert_eq!(target.order, 5);
    }
}
