//! One [`LayoutStyle`] written over another, field by field.
//!
//! A component's style is built from layers (a recipe's, a variant's, what
//! the application set). Laying one over another keeps the lower layer's
//! value wherever the upper one left a field at its default, down to the
//! fields of the nested groups (`paint.outline.width`, `theme.gap`).
//!
//! This used to go through `serde_json`: both layouts serialized, the trees
//! merged, the result deserialized. Every application then linked the whole
//! Style Model's `Serialize` and `Deserialize` for it (about 0.45 MiB of a
//! hosted binary). The fields are named here instead. Each struct is listed
//! exhaustively: a field added to one does not compile until it is listed,
//! so it cannot be silently left out of an overlay.

use crate::shared::{Shared, SharedDefault};
use crate::style_model::PaintColorSlots;
use crate::theme::ThemeLayout;
use crate::typography::TextTypography;
use crate::{
    BorderSides, ContainerStyle, GridPlacement, GridStyle, LayoutStyle, LogicalBoxEdges,
    LogicalEdges, OutlineSpec, PaintStyle, TextStyleExt, TransformStyle,
};

/// A struct of the Style Model whose fields overlay one by one.
trait Overlay: Sized {
    /// How many leaf fields this struct holds, its nested structs' included.
    const LEAVES: usize;

    /// Write over `self` each field `over` holds away from `default`.
    fn overlay(&mut self, default: &Self, over: &Self);

    /// The dotted path of each leaf field, under `prefix`.
    fn leaf_paths(prefix: &str, out: &mut Vec<String>);
}

/// A nested struct held in place.
fn plain<T: Overlay + PartialEq>(base: &mut T, default: &T, over: &T) {
    if over != default {
        base.overlay(default, over);
    }
}

/// A nested struct held as [`Shared`]: untouched, and so still shared,
/// unless `over` sets something in it.
fn shared<T: Overlay + SharedDefault + PartialEq>(
    base: &mut Shared<T>,
    default: &Shared<T>,
    over: &Shared<T>,
) {
    if over.ptr_eq(default) || over == default {
        return;
    }
    let base: &mut T = base;
    base.overlay(default, over);
}

macro_rules! overlay {
    (
        $ty:ident { $($leaf:ident),* $(,)? }
        nested { $($nested:ident: $kind:ident $nested_ty:ident),* $(,)? }
    ) => {
        impl Overlay for $ty {
            const LEAVES: usize = 0 $(+ { stringify!($leaf); 1 })* $(+ <$nested_ty as Overlay>::LEAVES)*;

            fn overlay(&mut self, default: &Self, over: &Self) {
                // Exhaustive on purpose: see the module documentation.
                let $ty { $($leaf: _,)* $($nested: _,)* } = over;
                $(
                    if over.$leaf != default.$leaf {
                        self.$leaf = over.$leaf.clone();
                    }
                )*
                $( $kind(&mut self.$nested, &default.$nested, &over.$nested); )*
            }

            fn leaf_paths(prefix: &str, out: &mut Vec<String>) {
                $( out.push(format!("{prefix}{}", stringify!($leaf))); )*
                $(
                    <$nested_ty as Overlay>::leaf_paths(
                        &format!("{prefix}{}.", stringify!($nested)),
                        out,
                    );
                )*
            }
        }
    };
}

macro_rules! overlay_sub {
    (margin, LogicalEdges { $($f:ident),* $(,)? }) => {};
    (inset, LogicalEdges { $($f:ident),* $(,)? }) => {};
    ($sub:ident, $sub_ty:ident { $($f:ident),* $(,)? }) => {
        overlay! {
            $sub_ty { $($f,)* }
            nested {}
        }
    };
}

macro_rules! gen_overlay_impls {
    (
        top { $([$top_var:ident => $top_field:ident : $top_ty:ty, ($($top_chg:tt)*), $top_sample:expr]),* $(,)? }
        groups {
            $(
                group $group:ident : $group_ty:ident, $mode:ident($mode_arg:ident) {
                    fields { $([$g_var:ident => $g_field:ident : $g_ty:ty, ($($g_chg:tt)*), $g_sample:expr]),* $(,)? }
                    nested {
                        $(
                            $sub:ident : $sub_kind:ident $sub_ty:ident, ($($sub_chg:tt)*) {
                                $([$s_var:ident => $s_field:ident : $s_ty:ty, $s_sample:expr]),* $(,)?
                            }
                        )*
                    }
                }
            )*
        }
    ) => {
        overlay! {
            LayoutStyle { $($top_field,)* }
            nested { $($group: shared $group_ty,)* }
        }
        $(
            overlay! {
                $group_ty { $($g_field,)* }
                nested { $($sub: $sub_kind $sub_ty,)* }
            }
            $(
                overlay_sub!($sub, $sub_ty { $($s_field),* });
            )*
        )*
    };
}

crate::with_layout_schema!(gen_overlay_impls);

impl LayoutStyle {
    /// How many fields [`Self::overlaid`] carries one by one. The Style
    /// Model's own count of them (the leaves of a serialized layout) is the
    /// same number; `nana-ui-css` holds the two together.
    pub const OVERLAY_LEAVES: usize = <LayoutStyle as Overlay>::LEAVES;

    /// The dotted path of every field [`Self::overlaid`] carries
    /// (`align_items`, `paint.outline.width`): the Style Model's leaves by
    /// their Rust names. A build tool that addresses fields by path (a
    /// compiled style patch does) checks its paths against these.
    pub fn overlay_leaf_paths() -> Vec<String> {
        let mut paths = Vec::with_capacity(Self::OVERLAY_LEAVES);
        <LayoutStyle as Overlay>::leaf_paths("", &mut paths);
        paths
    }

    /// `self` with each field `over` sets written over it: every field
    /// whose value differs from the default layout's. A nested group is
    /// written field by field; anything else (a value, an `Option`, an
    /// enum, a list) whole.
    pub fn overlaid(&self, over: &LayoutStyle) -> LayoutStyle {
        let mut layout = self.clone();
        layout.overlay(&LayoutStyle::default(), over);
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_leaf_has_a_path_of_its_own() {
        let paths = LayoutStyle::overlay_leaf_paths();
        assert_eq!(paths.len(), LayoutStyle::OVERLAY_LEAVES);
        let unique: std::collections::BTreeSet<&String> = paths.iter().collect();
        assert_eq!(unique.len(), paths.len());
        assert!(paths.iter().any(|path| path == "paint.outline.width"));
    }

    #[test]
    fn an_overlay_writes_what_the_upper_layer_set_and_keeps_the_rest() {
        let mut base = LayoutStyle {
            order: 3,
            ..LayoutStyle::default()
        };
        base.paint.outline.width = 2.0;
        // A field its group leaves out of its serialized form when unset.
        // The JSON merge this replaced took the whole group from the upper
        // layer whenever one was set, and lost this one.
        let space = crate::ThemeExpr::token(crate::ThemeToken::Space(crate::SpacingStep::Md));
        base.theme.scrollbar_room = Some(space.clone());
        let mut over = LayoutStyle {
            flex_reverse: true,
            ..LayoutStyle::default()
        };
        over.paint.outline.width = 5.0;
        over.theme.gap = Some(space.clone());
        let mut expected = base.clone();
        expected.flex_reverse = true;
        expected.paint.outline.width = 5.0;
        expected.theme.gap = Some(space);
        assert_eq!(base.overlaid(&over), expected);
        // Nothing set above: the lower layer comes through, groups still shared.
        let through = base.overlaid(&LayoutStyle::default());
        assert_eq!(through, base);
        assert!(through.paint.ptr_eq(&base.paint));
    }
}
