//! Allocation-free binary structural hashing for scene-node metadata and
//! delta non-placement equality checks.
//!
//! Avoids `std::fmt::Debug` / float-to-ASCII formatting on frame paths while
//! staying faithful to `PartialEq` semantics (including canonical `-0.0` bits
//! and full field coverage across `LayoutStyle`, `ComputedStyle`,
//! `ExtractedNode`, `PaintRecording`, `WidgetPaintOutput`, and `SceneGpuNode`).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::dynamic_layout::{
    AdaptationProfile, AxisElasticity, DiscreteAdaptation, DiscreteCandidate, ElasticFloor,
    ElasticLength, KeepWith, LayoutCost,
};
use nana_ui_core::material::{MaterialProgram, MaterialRef, MaterialTexture};
use nana_ui_core::motion::{
    GlyphEasing, GlyphEffect, GlyphEffectChain, GlyphEffectKind, GlyphIntro, GlyphPresentation,
    MotionTrackId, RevealSchedule, TextTransitions,
};
use nana_ui_core::rich_text::{
    RichEmphasisStyle, RichLabelStyle, RichObject, RichObjectContent, RichObjectFlow,
    RichPaintStyle, RichShapeStyle, RichSpanStyle, RichText, RichTextShadow, RichTextStroke,
    TextStrokeJoin, TextStrokePlacement,
};
use nana_ui_core::scrollbar::{ScrollEdgeFade, ScrollbarMetrics, ScrollbarSkin};
use nana_ui_core::shared::{Shared, SharedDefault};
use nana_ui_core::style_model::{
    PaintColor, PaintColorSlots, SemanticColor, SemanticColorMix, SemanticColorRole,
    SemanticPalette, StyleModelRef, ThemeColorPairRef,
};
use nana_ui_core::theme::{
    ChromeRadii, CornerShape, ElevationRole, FocusRingMetrics, KeycapMetrics, OpacityTokens,
    SwitchMetrics, ThemeAppearance, ThemeExpr, ThemeLayout, ThemeMetrics, ThemeScopeId, ThemeToken,
    TreeMetrics,
};
use nana_ui_core::typography::{
    DominantBaselineSpec, FontKerningSpec, FontVariationSetting, HyphensSpec, LineBreakSpec,
    TextAutospaceSpec, TextEmphasis, TextEmphasisColor, TextEmphasisPosition, TextEmphasisShape,
    TextEmphasisStyle, TextJustifySpec, TextSpacingTrimSpec, TextTypography, TextWrapStyleSpec,
};
use nana_ui_core::{
    AlignSpec, AnchorSpec, BackdropFilter, BackfaceVisibility, BackgroundImage, BackgroundImageFit,
    BackgroundPosition, BackgroundRepeat, BorderImageSlice, BorderImageSpec, BorderSides,
    BorderStyle, BoxShadowSpec, BoxSizing, CalcExprRef, ClipCircle, ClipEllipse, ClipInset,
    ClipPath, ClipPoint, ClipShapeRadius, ColorFilter, ContainerStyle, ContainerType, ContentFit,
    CssGradient, CursorSpec, DirSpec, DisplaySpec, FilterDropShadow, FlexDirection, FlexWrap,
    FontFeatureSetting, FontSizeContext, GradientStop, GridAutoFlow, GridLine, GridPlacement,
    GridRepeatAuto, GridStyle, GridTemplateAreas, GridTrack, GridTrackListUnsupported,
    HitTestBehavior, Icon, ImageSampling, JustifySpec, LayoutStyle, LengthSpec, LineHeightSpec,
    LinearGradient, LogicalBoxEdges, LogicalEdges, LogicalRect, MaskImage, MaskKind, MixBlendMode,
    OutlineSpec, OutlineStyle, OverflowSpec, OverflowWrapSpec, OverlayMount, PaddingSpec,
    PaintMat4, PaintStyle, PaintTransform, ParentBox, PointerEventsSpec, PopoverAlignment,
    PopoverPlacement, PositionSpec, PresentationMask, PresentationMaskSpace, RadialGradient,
    TextAlignSpec, TextDecorationLine, TextDecorationStyle, TextOrientationSpec, TextShadowSpec,
    TextStrokeSpec, TextStyleExt, TextWrapBreak, TransformBox, TransformOrigin, TransformStyle,
    UserSelectSpec, VerticalAlignSpec, ViewportAxes, ViewportAxis, VisibilitySpec, WhiteSpaceSpec,
    WindowResizeEdge, WordBreakSpec, WritingModeSpec,
};
use nana_ui_scene_ir::{
    ColorStop, ComponentElevation, ComputedStyle, CornerRadii, CustomPassNode, DropHoverOverlay,
    ExtractedCompositor, ExtractedNode, ExtractedStyle, ExtractedTextSpan, FillRule, FontStrut,
    Gradient, GradientColorSpace, GradientExtend, GradientShape, HostTextureNode, ImageFit,
    InheritedStyle, InheritedStyleExt, InlineGpuNode, LayoutBox, LineCap, LineJoin, NodeKind,
    NodeTextBounds, Paint, PaintImage, PaintOp, PaintPath, PaintPattern, PaintRecording,
    PaintShadow, PathVerb, PatternRepeat, Radius, ResolvedGradient, ResolvedPaint,
    ResolvedPaintTextDecoration, ResolvedPaintTextEffects, ResolvedPaintTextStroke,
    ResolvedPattern, RetainedTextLayout, RichEditorMarks, RootSurfacePaint, SceneGpuNode,
    ScrollOffset, StableNodeId, StrokeStyle, TextContent, TextHorizontalAlignment, TextMetrics,
    TextShapeConstraints, TextShaping, TextVerticalAlignment, TextureSlotName, VisualParent,
    VisualRole, WidgetBatchColors, WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetGlyph,
    WidgetIcon, WidgetImage, WidgetModalFrame, WidgetNodeText, WidgetPaintOp, WidgetPaintOutput,
    WidgetQuad, WidgetQuadBatch, WidgetRootSurface, WidgetStroke, WidgetTaggedOp, WidgetText,
    WidgetTextInherit, WidgetTextSpans, WidgetTextStyleOverride, WidgetTextWriting,
};

#[derive(Clone, Copy)]
pub(super) struct HashAcc(u64, u64);

impl HashAcc {
    #[inline]
    pub(super) const fn new() -> Self {
        Self(0x9e37_79b9_7f4a_7c15, 0xbf58_476d_1ce4_e5b9)
    }

    #[inline]
    pub(super) fn mix(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        self.0 = self.0.rotate_left(27);
        self.1 = (self.1 ^ v.rotate_left(13)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        self.1 = self.1.rotate_left(31);
    }

    #[inline]
    pub(super) fn u8(&mut self, v: u8) {
        self.mix(u64::from(v));
    }

    #[inline]
    pub(super) fn bool(&mut self, v: bool) {
        self.mix(u64::from(v));
    }

    #[inline]
    pub(super) fn u32(&mut self, v: u32) {
        self.mix(u64::from(v));
    }

    #[inline]
    pub(super) fn u64(&mut self, v: u64) {
        self.mix(v);
    }

    #[inline]
    pub(super) fn f32(&mut self, v: f32) {
        let bits = if v == 0.0 { 0u32 } else { v.to_bits() };
        self.mix(u64::from(bits));
    }

    #[inline]
    pub(super) fn f64(&mut self, v: f64) {
        let bits = if v == 0.0 { 0u64 } else { v.to_bits() };
        self.mix(bits);
    }

    #[inline]
    pub(super) fn bytes(&mut self, data: &[u8]) {
        self.mix(data.len() as u64);
        let mut i = 0;
        while i + 8 <= data.len() {
            let chunk = u64::from_le_bytes(data[i..i + 8].try_into().unwrap());
            self.mix(chunk);
            i += 8;
        }
        if i < data.len() {
            let mut tail = [0u8; 8];
            tail[..data.len() - i].copy_from_slice(&data[i..]);
            self.mix(u64::from_le_bytes(tail));
        }
    }

    #[inline]
    pub(super) const fn finish(self) -> u128 {
        ((self.0 as u128) << 64) | (self.1 as u128)
    }
}

impl Hasher for HashAcc {
    #[inline]
    fn finish(&self) -> u64 {
        self.0 ^ self.1
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.bytes(bytes);
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.u8(i);
    }

    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.u32(i);
    }

    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

pub(super) fn hash_str_64(s: &str) -> u64 {
    let mut h = HashAcc::new();
    h.bytes(s.as_bytes());
    h.0 ^ h.1
}

pub(super) trait BinHash {
    fn bin_hash(&self, h: &mut HashAcc);
}

macro_rules! impl_bin_hash_std {
    ($($ty:ty),* $(,)?) => {
        $(
            impl BinHash for $ty {
                #[inline]
                fn bin_hash(&self, h: &mut HashAcc) {
                    self.hash(h);
                }
            }
        )*
    };
}

impl_bin_hash_std!(
    bool,
    u8,
    i8,
    u16,
    i16,
    u32,
    i32,
    u64,
    i64,
    usize,
    isize,
    str,
    String,
    (),
    Duration,
    StableNodeId,
    TextureSlotName,
    MotionTrackId,
    ThemeColorPairRef,
    SemanticColorRole,
    CalcExprRef,
    CursorSpec,
    DirSpec,
    WritingModeSpec,
    TextOrientationSpec,
    WordBreakSpec,
    TextWrapBreak,
    MixBlendMode,
    MaskKind,
    BackfaceVisibility,
    ContainerType,
    FontFeatureSetting,
    ElevationRole,
    ThemeAppearance,
    ThemeToken,
    GlyphEffectKind,
    GlyphEasing,
    Icon,
    ContentFit,
    ImageSampling,
    WindowResizeEdge,
);

impl BinHash for f32 {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.f32(*self);
    }
}

impl BinHash for f64 {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.f64(*self);
    }
}

impl<T: BinHash + ?Sized> BinHash for &T {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        (*self).bin_hash(h);
    }
}

impl<T: BinHash + ?Sized> BinHash for Arc<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        (**self).bin_hash(h);
    }
}

impl<T: BinHash + ?Sized> BinHash for Box<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        (**self).bin_hash(h);
    }
}

impl<T: BinHash + Clone> BinHash for Cow<'_, T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        (**self).bin_hash(h);
    }
}

impl<T: BinHash + SharedDefault> BinHash for Shared<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        if self.is_shared_default() {
            h.u8(0);
        } else {
            h.u8(1);
            (**self).bin_hash(h);
        }
    }
}

impl<T: BinHash> BinHash for Option<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            None => h.u8(0),
            Some(v) => {
                h.u8(1);
                v.bin_hash(h);
            }
        }
    }
}

impl<T: BinHash> BinHash for [T] {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u64(self.len() as u64);
        for item in self {
            item.bin_hash(h);
        }
    }
}

impl<T: BinHash> BinHash for Vec<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.as_slice().bin_hash(h);
    }
}

impl<T: BinHash, const N: usize> BinHash for [T; N] {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        for item in self {
            item.bin_hash(h);
        }
    }
}

impl<A: BinHash, B: BinHash> BinHash for (A, B) {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.0.bin_hash(h);
        self.1.bin_hash(h);
    }
}

impl<A: BinHash, B: BinHash, C: BinHash> BinHash for (A, B, C) {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.0.bin_hash(h);
        self.1.bin_hash(h);
        self.2.bin_hash(h);
    }
}

impl<T: BinHash> BinHash for Range<T> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.start.bin_hash(h);
        self.end.bin_hash(h);
    }
}

impl<K: BinHash, V: BinHash> BinHash for BTreeMap<K, V> {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u64(self.len() as u64);
        for (k, v) in self {
            k.bin_hash(h);
            v.bin_hash(h);
        }
    }
}

impl BinHash for LayoutBox {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
        self.width.bin_hash(h);
        self.height.bin_hash(h);
    }
}

impl BinHash for LogicalRect {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
        self.width.bin_hash(h);
        self.height.bin_hash(h);
    }
}

impl BinHash for HitTestBehavior {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Auto => h.u8(0),
            Self::Client => h.u8(1),
            Self::PassThrough => h.u8(2),
            Self::Drag => h.u8(3),
            Self::Resize(edge) => {
                h.u8(4);
                edge.bin_hash(h);
            }
        }
    }
}

impl BinHash for LayoutCost {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Finite(c) => {
                h.u8(0);
                c.bin_hash(h);
            }
            Self::Forbidden => h.u8(1),
        }
    }
}

impl BinHash for ElasticFloor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Px(px) => {
                h.u8(0);
                px.bin_hash(h);
            }
            Self::Fraction(parts) => {
                h.u8(1);
                parts.bin_hash(h);
            }
        }
    }
}

impl BinHash for ElasticLength {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.floor.bin_hash(h);
        self.cost.bin_hash(h);
    }
}

impl BinHash for AxisElasticity {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.padding.bin_hash(h);
        self.gap.bin_hash(h);
        self.content_gap.bin_hash(h);
    }
}

impl BinHash for KeepWith {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for DiscreteCandidate {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.saves_px.bin_hash(h);
        self.cost.bin_hash(h);
    }
}

impl BinHash for DiscreteAdaptation {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.candidates.bin_hash(h);
        self.hysteresis_px.bin_hash(h);
    }
}

impl BinHash for AdaptationProfile {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.inline.bin_hash(h);
        self.block.bin_hash(h);
        self.aggregate_children.bin_hash(h);
        self.solve_overflow.bin_hash(h);
        self.break_before.bin_hash(h);
        self.break_after.bin_hash(h);
        self.keep_with.bin_hash(h);
        self.discrete.bin_hash(h);
    }
}

impl BinHash for ScrollOffset {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
    }
}

// --- Style model, palette, material, theme -----------------------------------

impl BinHash for SemanticColorMix {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        let (first, second, weight) = self.parts();
        first.bin_hash(h);
        second.bin_hash(h);
        weight.bin_hash(h);
    }
}

impl BinHash for PaintColor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Srgb { rgba } => {
                h.u8(0);
                rgba.bin_hash(h);
            }
            Self::Oklch {
                l,
                c,
                h: hue,
                alpha,
            } => {
                h.u8(1);
                l.bin_hash(h);
                c.bin_hash(h);
                hue.bin_hash(h);
                alpha.bin_hash(h);
            }
            Self::Hsv {
                h: hue,
                s,
                v,
                alpha,
            } => {
                h.u8(2);
                hue.bin_hash(h);
                s.bin_hash(h);
                v.bin_hash(h);
                alpha.bin_hash(h);
            }
            Self::LinearScRgb { channels, alpha } => {
                h.u8(3);
                channels.bin_hash(h);
                alpha.bin_hash(h);
            }
            Self::ThemeRole { role } => {
                h.u8(4);
                role.bin_hash(h);
            }
            Self::ThemeMix(mix) => {
                h.u8(5);
                mix.bin_hash(h);
            }
            Self::ThemePair(pair) => {
                h.u8(6);
                pair.bin_hash(h);
            }
        }
    }
}

impl BinHash for SemanticColor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.r.bin_hash(h);
        self.g.bin_hash(h);
        self.b.bin_hash(h);
        self.a.bin_hash(h);
    }
}

impl BinHash for ScrollbarMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.thickness.bin_hash(h);
        self.thumb_thickness.bin_hash(h);
        self.thumb_active_thickness.bin_hash(h);
        self.thumb_min_length.bin_hash(h);
        self.track_inset.bin_hash(h);
        self.page_fraction.bin_hash(h);
    }
}

impl BinHash for SwitchMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.track_width.bin_hash(h);
        self.track_height.bin_hash(h);
        self.label_gap.bin_hash(h);
    }
}

impl BinHash for TreeMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.row_gap.bin_hash(h);
        self.indent.bin_hash(h);
        self.inset.bin_hash(h);
        self.disclosure.bin_hash(h);
        self.icon.bin_hash(h);
    }
}

impl BinHash for KeycapMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.height.bin_hash(h);
        self.edge.bin_hash(h);
    }
}

impl BinHash for CornerShape {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Round => h.u8(0),
            Self::Superellipse(k) => {
                h.u8(1);
                k.bin_hash(h);
            }
        }
    }
}

impl BinHash for FocusRingMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.offset.bin_hash(h);
    }
}

impl BinHash for ChromeRadii {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.xs.bin_hash(h);
        self.sm.bin_hash(h);
        self.md.bin_hash(h);
        self.lg.bin_hash(h);
        self.menu_row.bin_hash(h);
        self.field.bin_hash(h);
        self.tree_row.bin_hash(h);
        self.list_item.bin_hash(h);
    }
}

impl BinHash for ThemeScopeId {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.0.bin_hash(h);
    }
}

impl BinHash for ThemeExpr {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.constant.bin_hash(h);
        self.terms.bin_hash(h);
    }
}

impl BinHash for ThemeLayout {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.visit_slots(|slot| slot.bin_hash(h));
    }
}

impl BinHash for ThemeMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.radius_xs.bin_hash(h);
        self.radius_sm.bin_hash(h);
        self.radius_md.bin_hash(h);
        self.radius_lg.bin_hash(h);
        self.radius_xl.bin_hash(h);
        self.radius_xxl.bin_hash(h);
        self.compact_control_height.bin_hash(h);
        self.control_height.bin_hash(h);
        self.compact_control_padding_x.bin_hash(h);
        self.control_padding_x.bin_hash(h);
        self.selection_height.bin_hash(h);
        self.icon_button_size.bin_hash(h);
        self.panel_padding_x.bin_hash(h);
        self.panel_padding_y.bin_hash(h);
        self.field_padding_x.bin_hash(h);
        self.list_item_padding_x.bin_hash(h);
        self.large_control_padding_x.bin_hash(h);
        self.scrollbar.bin_hash(h);
        self.switch.bin_hash(h);
        self.tree.bin_hash(h);
        self.keycap.bin_hash(h);
        self.corner_shape.bin_hash(h);
        self.focus_ring.bin_hash(h);
    }
}

impl BinHash for SemanticPalette {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.background.bin_hash(h);
        self.surface.bin_hash(h);
        self.subtle.bin_hash(h);
        self.raised.bin_hash(h);
        self.header.bin_hash(h);
        self.hover.bin_hash(h);
        self.active.bin_hash(h);
        self.selected.bin_hash(h);
        self.selected_hover.bin_hash(h);
        self.selected_pressed.bin_hash(h);
        self.border.bin_hash(h);
        self.border_soft.bin_hash(h);
        self.border_strong.bin_hash(h);
        self.text.bin_hash(h);
        self.muted.bin_hash(h);
        self.faint.bin_hash(h);
        self.accent.bin_hash(h);
        self.accent_strong.bin_hash(h);
        self.accent_soft.bin_hash(h);
        self.accent_soft_hover.bin_hash(h);
        self.accent_soft_pressed.bin_hash(h);
        self.accent_on_soft.bin_hash(h);
        self.accent_text.bin_hash(h);
        self.focus_surface.bin_hash(h);
        self.focus_border.bin_hash(h);
        self.focus_text.bin_hash(h);
        self.highlight.bin_hash(h);
        self.highlight_hover.bin_hash(h);
        self.highlight_pressed.bin_hash(h);
        self.highlight_text.bin_hash(h);
        self.success.bin_hash(h);
        self.warning.bin_hash(h);
        self.danger.bin_hash(h);
    }
}

impl BinHash for OpacityTokens {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.warning_soft.bin_hash(h);
        self.warning_soft_hover.bin_hash(h);
        self.warning_soft_pressed.bin_hash(h);
        self.danger_soft_hover.bin_hash(h);
        self.danger_soft_pressed.bin_hash(h);
        self.secondary_text.bin_hash(h);
        self.disabled.bin_hash(h);
        self.notice_tint.bin_hash(h);
    }
}

impl BinHash for StyleModelRef {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.theme_appearance.bin_hash(h);
        self.metrics.bin_hash(h);
        self.palette.bin_hash(h);
        self.titlebar.bin_hash(h);
        self.on_media.bin_hash(h);
        self.modal_scrim.bin_hash(h);
        self.opacity.bin_hash(h);
    }
}

impl BinHash for PaintColorSlots {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.color.bin_hash(h);
        self.background.bin_hash(h);
        self.border.bin_hash(h);
        self.border_top.bin_hash(h);
        self.border_right.bin_hash(h);
        self.border_bottom.bin_hash(h);
        self.border_left.bin_hash(h);
        self.outline.bin_hash(h);
        self.selection_background.bin_hash(h);
        self.selection_color.bin_hash(h);
        self.placeholder_color.bin_hash(h);
    }
}

impl BinHash for MaterialProgram {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.source.bin_hash(h);
    }
}

impl BinHash for MaterialTexture {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.size.bin_hash(h);
        h.bytes(&self.rgba);
    }
}

impl BinHash for MaterialRef {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.id().bin_hash(h);
        self.revision().bin_hash(h);
        self.program().bin_hash(h);
        self.parameters().bin_hash(h);
        self.textures().bin_hash(h);
    }
}

impl BinHash for PresentationMaskSpace {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PresentationMask {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.material.bin_hash(h);
        self.space.bin_hash(h);
        self.start.bin_hash(h);
        self.duration.bin_hash(h);
    }
}

impl BinHash for OverlayMount {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

// --- Core layout / box_layout / units / paint / grid -------------------------

impl BinHash for FlexDirection {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for AlignSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for JustifySpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for OverflowSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for DisplaySpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextAlignSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for VerticalAlignSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Baseline => h.u8(0),
            Self::Sub => h.u8(1),
            Self::Super => h.u8(2),
            Self::TextTop => h.u8(3),
            Self::TextBottom => h.u8(4),
            Self::Middle => h.u8(5),
            Self::Top => h.u8(6),
            Self::Bottom => h.u8(7),
            Self::Offset(spec) => {
                h.u8(8);
                spec.bin_hash(h);
            }
        }
    }
}

impl BinHash for WhiteSpaceSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for OverflowWrapSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PopoverPlacement {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PopoverAlignment {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for AnchorSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.rect.bin_hash(h);
        self.placement.bin_hash(h);
        self.alignment.bin_hash(h);
        self.gap.bin_hash(h);
        self.room.bin_hash(h);
        self.cap.bin_hash(h);
    }
}

impl BinHash for PositionSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for BoxSizing {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for FlexWrap {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for ViewportAxis {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for ViewportAxes {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.height.bin_hash(h);
    }
}

impl BinHash for FontSizeContext {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.root_px.bin_hash(h);
        self.element_px.bin_hash(h);
    }
}

impl BinHash for LineHeightSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Relative(v) => {
                h.u8(0);
                v.bin_hash(h);
            }
            Self::Absolute(v) => {
                h.u8(1);
                v.bin_hash(h);
            }
        }
    }
}

impl BinHash for LengthSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Px(v) => {
                h.u8(0);
                v.bin_hash(h);
            }
            Self::Percent(v) => {
                h.u8(1);
                v.bin_hash(h);
            }
            Self::Em(v) => {
                h.u8(2);
                v.bin_hash(h);
            }
            Self::Rem(v) => {
                h.u8(3);
                v.bin_hash(h);
            }
            Self::Viewport { axis, value } => {
                h.u8(4);
                axis.bin_hash(h);
                value.bin_hash(h);
            }
            Self::PercentOffset { offset_q7, percent } => {
                h.u8(5);
                offset_q7.bin_hash(h);
                percent.bin_hash(h);
            }
            Self::Calc(r) => {
                h.u8(6);
                r.bin_hash(h);
            }
            Self::Fill => h.u8(7),
            Self::Shrink => h.u8(8),
            Self::Auto => h.u8(9),
            Self::MinContent => h.u8(10),
            Self::MaxContent => h.u8(11),
            Self::FitContent => h.u8(12),
        }
    }
}

impl BinHash for PaddingSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.top.bin_hash(h);
        self.right.bin_hash(h);
        self.bottom.bin_hash(h);
        self.left.bin_hash(h);
    }
}

impl BinHash for ParentBox {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.height.bin_hash(h);
    }
}

impl BinHash for VisibilitySpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PointerEventsSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for UserSelectSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for BorderStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for OutlineStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for OutlineSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.style.bin_hash(h);
    }
}

impl BinHash for BoxShadowSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.offset_x.bin_hash(h);
        self.offset_y.bin_hash(h);
        self.blur_radius.bin_hash(h);
        self.spread_radius.bin_hash(h);
        self.color.bin_hash(h);
        self.inset.bin_hash(h);
    }
}

impl BinHash for TextShadowSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.offset_x.bin_hash(h);
        self.offset_y.bin_hash(h);
        self.blur_radius.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for TextStrokeSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for TextDecorationLine {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.underline.bin_hash(h);
        self.line_through.bin_hash(h);
        self.overline.bin_hash(h);
    }
}

impl BinHash for TextDecorationStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for GradientStop {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.position.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for LinearGradient {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.angle_deg.bin_hash(h);
        self.stops.bin_hash(h);
    }
}

impl BinHash for RadialGradient {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.circle.bin_hash(h);
        self.center.bin_hash(h);
        self.stops.bin_hash(h);
    }
}

impl BinHash for CssGradient {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Linear(g) => {
                h.u8(0);
                g.bin_hash(h);
            }
            Self::Radial(g) => {
                h.u8(1);
                g.bin_hash(h);
            }
        }
    }
}

impl BinHash for BackgroundImageFit {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for BackgroundRepeat {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for BackgroundPosition {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
    }
}

impl BinHash for BackgroundImage {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Gradient(g) => {
                h.u8(0);
                g.bin_hash(h);
            }
            Self::Url {
                url,
                fit,
                size_width,
                size_height,
                position,
                repeat,
                sampling,
            } => {
                h.u8(1);
                url.bin_hash(h);
                fit.bin_hash(h);
                size_width.bin_hash(h);
                size_height.bin_hash(h);
                position.bin_hash(h);
                repeat.bin_hash(h);
                sampling.bin_hash(h);
            }
        }
    }
}

impl BinHash for MaskImage {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Gradient(g) => {
                h.u8(0);
                g.bin_hash(h);
            }
            Self::Url(url) => {
                h.u8(1);
                url.bin_hash(h);
            }
        }
    }
}

impl BinHash for BorderImageSlice {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Number(v) => {
                h.u8(0);
                v.bin_hash(h);
            }
            Self::Percent(v) => {
                h.u8(1);
                v.bin_hash(h);
            }
        }
    }
}

impl BinHash for BorderImageSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.source.bin_hash(h);
        self.slice.bin_hash(h);
        self.fill.bin_hash(h);
    }
}

impl BinHash for ClipShapeRadius {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::ClosestSide => h.u8(0),
            Self::FarthestSide => h.u8(1),
            Self::Length(l) => {
                h.u8(2);
                l.bin_hash(h);
            }
        }
    }
}

impl BinHash for ClipPoint {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
    }
}

impl BinHash for ClipInset {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.top.bin_hash(h);
        self.right.bin_hash(h);
        self.bottom.bin_hash(h);
        self.left.bin_hash(h);
        self.round.bin_hash(h);
    }
}

impl BinHash for ClipCircle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.radius.bin_hash(h);
        self.cx.bin_hash(h);
        self.cy.bin_hash(h);
    }
}

impl BinHash for ClipEllipse {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.rx.bin_hash(h);
        self.ry.bin_hash(h);
        self.cx.bin_hash(h);
        self.cy.bin_hash(h);
    }
}

impl BinHash for ClipPath {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Inset(c) => {
                h.u8(0);
                c.bin_hash(h);
            }
            Self::Polygon(pts) => {
                h.u8(1);
                pts.bin_hash(h);
            }
            Self::Circle(c) => {
                h.u8(2);
                c.bin_hash(h);
            }
            Self::Ellipse(c) => {
                h.u8(3);
                c.bin_hash(h);
            }
        }
    }
}

impl BinHash for FilterDropShadow {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.offset_x.bin_hash(h);
        self.offset_y.bin_hash(h);
        self.blur_radius.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for ColorFilter {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.brightness.bin_hash(h);
        self.saturate.bin_hash(h);
        self.contrast.bin_hash(h);
        self.hue_rotate_deg.bin_hash(h);
        self.invert.bin_hash(h);
        self.opacity.bin_hash(h);
        self.blur_radius.bin_hash(h);
        self.drop_shadow.bin_hash(h);
    }
}

impl BinHash for BackdropFilter {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.blur_radius.bin_hash(h);
        self.saturate.bin_hash(h);
    }
}

impl BinHash for ScrollEdgeFade {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.top.bin_hash(h);
        self.bottom.bin_hash(h);
    }
}

impl BinHash for ScrollbarSkin {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.thickness.bin_hash(h);
        self.thumb_thickness.bin_hash(h);
        self.thumb_active_thickness.bin_hash(h);
        self.track_color.bin_hash(h);
        self.thumb_color.bin_hash(h);
        self.thumb_hot_color.bin_hash(h);
        self.room.bin_hash(h);
    }
}

impl BinHash for PaintStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.background_material.bin_hash(h);
        self.border_material.bin_hash(h);
        self.text_material.bin_hash(h);
        self.visibility.bin_hash(h);
        self.border_radii.bin_hash(h);
        self.box_shadows.bin_hash(h);
        self.elevation.bin_hash(h);
        self.scrollbar.bin_hash(h);
        self.scroll_edge_fade.bin_hash(h);
        self.text_shadows.bin_hash(h);
        self.text_stroke.bin_hash(h);
        self.paint_order_stroke_first.bin_hash(h);
        self.outline.bin_hash(h);
        self.mix_blend.bin_hash(h);
        self.wide_filter_blur.bin_hash(h);
        self.motion_shutter.bin_hash(h);
        self.border_image.bin_hash(h);
        self.background_layers.bin_hash(h);
        self.content_image.bin_hash(h);
        self.object_fit.bin_hash(h);
        self.object_position.bin_hash(h);
        self.mask.bin_hash(h);
        self.clip_path.bin_hash(h);
        self.filter.bin_hash(h);
        self.backdrop_filter.bin_hash(h);
    }
}

impl BinHash for PaintTransform {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.a.bin_hash(h);
        self.b.bin_hash(h);
        self.c.bin_hash(h);
        self.d.bin_hash(h);
        self.e.bin_hash(h);
        self.f.bin_hash(h);
    }
}

impl BinHash for PaintMat4 {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.m.bin_hash(h);
    }
}

impl BinHash for TransformBox {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TransformOrigin {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.x.bin_hash(h);
        self.y.bin_hash(h);
    }
}

impl BinHash for TransformStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        // An extracted node's percentages are pixels already.
        debug_assert!(self.relative_translation.is_none());
        self.transform.bin_hash(h);
        self.transform_3d.bin_hash(h);
        self.origin.bin_hash(h);
        self.css_perspective.bin_hash(h);
        self.perspective_origin.bin_hash(h);
        self.preserve_3d.bin_hash(h);
        self.backface_visibility.bin_hash(h);
        self.transform_box.bin_hash(h);
    }
}

impl BinHash for LogicalEdges {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.inline_start.bin_hash(h);
        self.inline_end.bin_hash(h);
        self.block_start.bin_hash(h);
        self.block_end.bin_hash(h);
    }
}

impl BinHash for LogicalBoxEdges {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.padding.bin_hash(h);
        self.margin.bin_hash(h);
        self.inset.bin_hash(h);
    }
}

impl BinHash for BorderSides {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.top_width.bin_hash(h);
        self.right_width.bin_hash(h);
        self.bottom_width.bin_hash(h);
        self.left_width.bin_hash(h);
        self.top_style.bin_hash(h);
        self.right_style.bin_hash(h);
        self.bottom_style.bin_hash(h);
        self.left_style.bin_hash(h);
    }
}

impl BinHash for ContainerStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.container_type.bin_hash(h);
        self.container_name.bin_hash(h);
    }
}

impl BinHash for TextEmphasisShape {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextEmphasisStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::None => h.u8(0),
            Self::Mark { shape, open } => {
                h.u8(1);
                shape.bin_hash(h);
                open.bin_hash(h);
            }
            Self::String(s) => {
                h.u8(2);
                s.bin_hash(h);
            }
        }
    }
}

impl BinHash for TextEmphasisPosition {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.under.bin_hash(h);
        self.left.bin_hash(h);
    }
}

impl BinHash for TextEmphasisColor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::CurrentColor => h.u8(0),
            Self::Color(c) => {
                h.u8(1);
                c.bin_hash(h);
            }
        }
    }
}

impl BinHash for TextEmphasis {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.style.bin_hash(h);
        self.position.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for FontVariationSetting {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.tag.bin_hash(h);
        self.value.bin_hash(h);
    }
}

impl BinHash for FontKerningSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for LineBreakSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for HyphensSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextSpacingTrimSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextAutospaceSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextJustifySpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextWrapStyleSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextTypography {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.spacing_trim.bin_hash(h);
        self.autospace.bin_hash(h);
        self.justify.bin_hash(h);
        self.wrap_style.bin_hash(h);
        self.justify_lines.bin_hash(h);
    }
}

impl BinHash for DominantBaselineSpec {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextStyleExt {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.font_family.bin_hash(h);
        self.letter_spacing.bin_hash(h);
        self.line_clamp.bin_hash(h);
        self.word_break.bin_hash(h);
        self.overflow_wrap.bin_hash(h);
        self.text_decoration.bin_hash(h);
        self.text_emphasis_style.bin_hash(h);
        self.text_emphasis_position.bin_hash(h);
        self.text_emphasis_color.bin_hash(h);
        self.font_features.bin_hash(h);
        self.font_variation_settings.bin_hash(h);
        self.font_kerning.bin_hash(h);
        self.line_break.bin_hash(h);
        self.hyphens.bin_hash(h);
        self.text_typography.bin_hash(h);
        self.text_orientation.bin_hash(h);
        self.dominant_baseline.bin_hash(h);
        self.vertical_align.bin_hash(h);
        self.placeholder_opacity.bin_hash(h);
    }
}

impl BinHash for GridTrack {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Px(v) => {
                h.u8(0);
                v.bin_hash(h);
            }
            Self::Percent(v) => {
                h.u8(1);
                v.bin_hash(h);
            }
            Self::Fr(v) => {
                h.u8(2);
                v.bin_hash(h);
            }
            Self::MinMax { min_px, fr, max_px } => {
                h.u8(3);
                min_px.bin_hash(h);
                fr.bin_hash(h);
                max_px.bin_hash(h);
            }
            Self::Auto => h.u8(4),
            Self::FitContent { limit_px } => {
                h.u8(5);
                limit_px.bin_hash(h);
            }
        }
    }
}

impl BinHash for GridTrackListUnsupported {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for GridRepeatAuto {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.kind.bin_hash(h);
        self.tracks.bin_hash(h);
        self.prefix.bin_hash(h);
        self.suffix.bin_hash(h);
        self.prefix_line_names.bin_hash(h);
        self.pattern_line_names.bin_hash(h);
        self.suffix_line_names.bin_hash(h);
    }
}

impl BinHash for GridAutoFlow {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for GridLine {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Auto => h.u8(0),
            Self::Index(n) => {
                h.u8(1);
                n.bin_hash(h);
            }
            Self::Span(n) => {
                h.u8(2);
                n.bin_hash(h);
            }
            Self::Name(s) => {
                h.u8(3);
                s.bin_hash(h);
            }
            Self::NthName(s, n) => {
                h.u8(4);
                s.bin_hash(h);
                n.bin_hash(h);
            }
        }
    }
}

impl BinHash for GridPlacement {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.column_start.bin_hash(h);
        self.column_end.bin_hash(h);
        self.row_start.bin_hash(h);
        self.row_end.bin_hash(h);
        self.area.bin_hash(h);
    }
}

impl BinHash for GridTemplateAreas {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.cells.bin_hash(h);
    }
}

impl BinHash for GridStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.columns.bin_hash(h);
        self.rows.bin_hash(h);
        self.auto_columns.bin_hash(h);
        self.auto_rows.bin_hash(h);
        self.auto_flow.bin_hash(h);
        self.columns_repeat.bin_hash(h);
        self.rows_repeat.bin_hash(h);
        self.columns_subgrid.bin_hash(h);
        self.rows_subgrid.bin_hash(h);
        self.placement.bin_hash(h);
        self.template_areas.bin_hash(h);
        self.column_line_names.bin_hash(h);
        self.row_line_names.bin_hash(h);
    }
}

impl BinHash for LayoutStyle {
    fn bin_hash(&self, h: &mut HashAcc) {
        macro_rules! hash_schema_all {
            (
                $style_ref:ident, $h:ident;
                top { $([$top_var:ident => $top_field:ident : $top_ty:ty, ($($top_chg:tt)*), $top_sample:expr]),* $(,)? }
                groups {
                    $(
                        group $group:ident : $group_ty:ty, $mode:ident($mode_arg:ident) {
                            fields { $($gf:tt)* }
                            nested { $($gn:tt)* }
                        }
                    )*
                }
            ) => {{
                let LayoutStyle { $($top_field,)* $($group,)* } = $style_ref;
                $(
                    $top_field.bin_hash($h);
                )*
                $(
                    $group.bin_hash($h);
                )*
            }};
        }
        nana_ui_core::with_layout_schema!(hash_schema_all; self, h);
    }
}

// --- Rich text & motion ------------------------------------------------------

impl BinHash for TextStrokeJoin {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextStrokePlacement {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for RichTextStroke {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width_px.bin_hash(h);
        self.color.bin_hash(h);
        self.join.bin_hash(h);
        self.placement.bin_hash(h);
    }
}

impl BinHash for RichTextShadow {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.offset.bin_hash(h);
        self.blur_px.bin_hash(h);
        self.spread_px.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for RichShapeStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.family.bin_hash(h);
        self.size_px.bin_hash(h);
        self.size_em.bin_hash(h);
        self.family_alias.bin_hash(h);
        self.weight.bin_hash(h);
        self.stretch_percent.bin_hash(h);
        self.italic.bin_hash(h);
        self.letter_spacing_px.bin_hash(h);
        self.features.bin_hash(h);
    }
}

impl BinHash for RichPaintStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.material.bin_hash(h);
        self.color.bin_hash(h);
        self.background_color.bin_hash(h);
        self.decoration.bin_hash(h);
        self.decoration_color.bin_hash(h);
        self.stroke.bin_hash(h);
        self.shadows.bin_hash(h);
    }
}

impl BinHash for RichEmphasisStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.style.bin_hash(h);
        self.position.bin_hash(h);
    }
}

impl BinHash for RichSpanStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.shape.bin_hash(h);
        self.paint.bin_hash(h);
        self.emphasis.bin_hash(h);
        self.effect.bin_hash(h);
    }
}

impl BinHash for RichLabelStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.fill.bin_hash(h);
        self.text.bin_hash(h);
        self.scale.bin_hash(h);
        self.weight.bin_hash(h);
        self.radius_px.bin_hash(h);
        self.icon.bin_hash(h);
        self.icon_round.bin_hash(h);
        self.padding_em.bin_hash(h);
        self.gap_em.bin_hash(h);
        self.underline.bin_hash(h);
    }
}

impl BinHash for RichObjectFlow {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for RichObjectContent {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Image { source } => {
                h.u8(0);
                source.bin_hash(h);
            }
            Self::HostTexture { slot } => {
                h.u8(1);
                slot.bin_hash(h);
            }
            Self::Chip { label, kind } => {
                h.u8(2);
                label.bin_hash(h);
                kind.bin_hash(h);
            }
            Self::Tag { label, kind } => {
                h.u8(3);
                label.bin_hash(h);
                kind.bin_hash(h);
            }
            Self::Label { label, style } => {
                h.u8(4);
                label.bin_hash(h);
                style.bin_hash(h);
            }
        }
    }
}

impl BinHash for RichObject {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.id.bin_hash(h);
        self.width_px.bin_hash(h);
        self.height_px.bin_hash(h);
        self.descent_px.bin_hash(h);
        self.flow.bin_hash(h);
        self.fit_width.bin_hash(h);
        self.content.bin_hash(h);
    }
}

impl BinHash for RichText {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.text().bin_hash(h);
        self.paragraph_alignments().bin_hash(h);
        h.u64(self.spans().len() as u64);
        for (range, span) in self.spans().iter() {
            range.bin_hash(h);
            span.bin_hash(h);
        }
        self.objects().bin_hash(h);
        self.rubies().bin_hash(h);
    }
}

impl BinHash for ExtractedCompositor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bindings.bin_hash(h);
        self.request_layer.bin_hash(h);
    }
}

impl BinHash for GlyphEffect {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.kind.bin_hash(h);
        self.amplitude.bin_hash(h);
        self.frequency_hz.bin_hash(h);
        self.stagger.bin_hash(h);
    }
}

impl BinHash for GlyphEffectChain {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.0.bin_hash(h);
    }
}

impl BinHash for GlyphIntro {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.fade.bin_hash(h);
        self.pop.bin_hash(h);
        self.rise_px.bin_hash(h);
        self.duration_s.bin_hash(h);
        self.easing.bin_hash(h);
    }
}

impl BinHash for RevealSchedule {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.start.bin_hash(h);
        self.at_s.bin_hash(h);
        self.limit.bin_hash(h);
        self.intro.bin_hash(h);
    }
}

impl BinHash for TextTransitions {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.entrance.bin_hash(h);
        self.exit.bin_hash(h);
        self.freeze_reveal.bin_hash(h);
        self.viewport.bin_hash(h);
    }
}

impl BinHash for GlyphPresentation {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.transitions.bin_hash(h);
        self.effects.bin_hash(h);
        self.effect_chains.bin_hash(h);
        self.reveal.bin_hash(h);
    }
}

// --- nana-ui-scene-ir contracts ----------------------------------------------

impl BinHash for NodeKind {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Document => h.u8(0),
            Self::Element { tag } => {
                h.u8(1);
                tag.bin_hash(h);
            }
            Self::Text => h.u8(2),
            Self::Comment => h.u8(3),
        }
    }
}

impl BinHash for VisualParent {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Root => h.u8(0),
            Self::TopLayer => h.u8(1),
            Self::Modal(id) => {
                h.u8(2);
                id.bin_hash(h);
            }
            Self::Node(id) => {
                h.u8(3);
                id.bin_hash(h);
            }
            Self::Overlay(id) => {
                h.u8(4);
                id.bin_hash(h);
            }
        }
    }
}

impl BinHash for TextHorizontalAlignment {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextVerticalAlignment {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for InheritedStyleExt {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.selection_background.bin_hash(h);
        self.selection_color.bin_hash(h);
        self.font_features.bin_hash(h);
        self.font_variations.bin_hash(h);
        self.text_typography.bin_hash(h);
        self.text_emphasis.bin_hash(h);
        self.language.hash(h);
        self.theme_scope.bin_hash(h);
    }
}

impl BinHash for InheritedStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.foreground.bin_hash(h);
        self.color.bin_hash(h);
        self.opacity.bin_hash(h);
        self.visibility.bin_hash(h);
        self.box_visible.bin_hash(h);
        self.visible.bin_hash(h);
        self.pointer_events.bin_hash(h);
        self.inert.bin_hash(h);
        self.cursor.bin_hash(h);
        self.user_select.bin_hash(h);
        self.font_size.bin_hash(h);
        self.font_weight.bin_hash(h);
        self.italic.bin_hash(h);
        self.font_family.bin_hash(h);
        self.line_height.bin_hash(h);
        self.letter_spacing.bin_hash(h);
        self.font_kerning.bin_hash(h);
        self.word_break.bin_hash(h);
        self.line_break.bin_hash(h);
        self.hyphens.bin_hash(h);
        self.direction.bin_hash(h);
        self.writing_mode.bin_hash(h);
        self.text_orientation.bin_hash(h);
        self.dominant_baseline.bin_hash(h);
        self.text_scale.bin_hash(h);
        self.font_size_base.bin_hash(h);
        self.line_height_base.bin_hash(h);
        self.ext.bin_hash(h);
    }
}

impl BinHash for ComputedStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.inherited.bin_hash(h);
        self.paint_colors.bin_hash(h);
        self.background.bin_hash(h);
        self.border_color.bin_hash(h);
        self.ring_color.bin_hash(h);
    }
}

impl BinHash for TextContent {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.value.as_str().bin_hash(h);
    }
}

impl BinHash for FontStrut {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.ascent.bin_hash(h);
        self.descent.bin_hash(h);
    }
}

impl BinHash for TextMetrics {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.height.bin_hash(h);
        self.ascent.bin_hash(h);
    }
}

impl BinHash for TextShaping {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for TextShapeConstraints {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.max_width.bin_hash(h);
        self.max_height.bin_hash(h);
        self.wrap.bin_hash(h);
        self.ellipsis.bin_hash(h);
        self.max_lines.bin_hash(h);
        self.shaping.bin_hash(h);
        self.preserve_lines.bin_hash(h);
        self.wrap_break.bin_hash(h);
    }
}

impl BinHash for RetainedTextLayout {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.id.hash(h);
        h.u64(Arc::as_ptr(&self.layout) as usize as u64);
    }
}

impl BinHash for ExtractedTextSpan {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.start.bin_hash(h);
        self.end.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for RichEditorMarks {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.selection.bin_hash(h);
        self.caret.bin_hash(h);
        self.show_editor_objects.bin_hash(h);
    }
}

impl BinHash for HostTextureNode {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.slot.bin_hash(h);
        self.fit.bin_hash(h);
        self.checkerboard.bin_hash(h);
        self.zoom.bin_hash(h);
        self.sampling.bin_hash(h);
        self.covers_subtree.bin_hash(h);
    }
}

impl BinHash for CustomPassNode {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.renderer_id.bin_hash(h);
        self.resource.bin_hash(h);
        self.revision.bin_hash(h);
        self.fit.bin_hash(h);
        self.params.bin_hash(h);
        self.dedicated_pass.bin_hash(h);
        self.covers_subtree.bin_hash(h);
    }
}

impl BinHash for InlineGpuNode {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.payload_type_id().hash(h);
        h.u64(Arc::as_ptr(&self.payload).cast::<()>() as usize as u64);
        self.ink_bounds.bin_hash(h);
        self.transition_until.bin_hash(h);
    }
}

impl BinHash for SceneGpuNode {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::HostTexture(n) => {
                h.u8(0);
                n.bin_hash(h);
            }
            Self::CustomPass(n) => {
                h.u8(1);
                n.bin_hash(h);
            }
            Self::InlineGpu(n) => {
                h.u8(2);
                n.bin_hash(h);
            }
        }
    }
}

impl BinHash for DropHoverOverlay {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.fill.bin_hash(h);
        self.border.bin_hash(h);
    }
}

// --- PaintRecording & PaintOp ------------------------------------------------

impl BinHash for nana_ui_scene_ir::PaintColor {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Role(r) => {
                h.u8(0);
                r.bin_hash(h);
            }
            Self::Mix(m) => {
                h.u8(1);
                m.bin_hash(h);
            }
            Self::Rgba(c) => {
                h.u8(2);
                c.bin_hash(h);
            }
            Self::Authoring(c) => {
                h.u8(3);
                c.bin_hash(h);
            }
        }
    }
}

impl BinHash for Radius {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Px(v) => {
                h.u8(0);
                v.bin_hash(h);
            }
            Self::Tier(t) => {
                h.u8(1);
                t.hash(h);
            }
        }
    }
}

impl BinHash for CornerRadii {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.0.bin_hash(h);
    }
}

impl BinHash for PaintShadow {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Elevation(e) => {
                h.u8(0);
                e.bin_hash(h);
            }
            Self::Custom {
                color,
                offset,
                blur,
                spread,
                inset,
            } => {
                h.u8(1);
                color.bin_hash(h);
                offset.bin_hash(h);
                blur.bin_hash(h);
                spread.bin_hash(h);
                inset.bin_hash(h);
            }
        }
    }
}

impl BinHash for FillRule {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for LineJoin {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for LineCap {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for StrokeStyle {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.join.bin_hash(h);
        self.cap.bin_hash(h);
        self.dash.bin_hash(h);
        self.dash_offset.bin_hash(h);
        self.miter_limit.bin_hash(h);
    }
}

impl BinHash for ColorStop {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.offset.bin_hash(h);
        self.color.bin_hash(h);
    }
}

impl BinHash for GradientShape {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Linear { start, end } => {
                h.u8(0);
                start.bin_hash(h);
                end.bin_hash(h);
            }
            Self::Radial { center, radius } => {
                h.u8(1);
                center.bin_hash(h);
                radius.bin_hash(h);
            }
            Self::RadialTwoCircle {
                start,
                start_radius,
                end,
                end_radius,
            } => {
                h.u8(2);
                start.bin_hash(h);
                start_radius.bin_hash(h);
                end.bin_hash(h);
                end_radius.bin_hash(h);
            }
            Self::Conic {
                center,
                start_angle,
            } => {
                h.u8(3);
                center.bin_hash(h);
                start_angle.bin_hash(h);
            }
        }
    }
}

impl BinHash for GradientColorSpace {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for GradientExtend {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for Gradient {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.shape.bin_hash(h);
        self.stops.bin_hash(h);
        self.extend.bin_hash(h);
        self.transform.bin_hash(h);
        self.color_space.bin_hash(h);
    }
}

impl BinHash for PatternRepeat {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PaintPattern {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.source.bin_hash(h);
        self.src_rect.bin_hash(h);
        self.repeat.bin_hash(h);
        self.transform.bin_hash(h);
        self.sampling.bin_hash(h);
    }
}

impl BinHash for ImageFit {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for PaintImage {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.source.bin_hash(h);
        self.src_rect.bin_hash(h);
        self.fit.bin_hash(h);
        self.radii.bin_hash(h);
        self.sampling.bin_hash(h);
        self.nine_slice.bin_hash(h);
        self.nine_slice_fill.bin_hash(h);
    }
}

impl BinHash for Paint {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Color(c) => {
                h.u8(0);
                c.bin_hash(h);
            }
            Self::Gradient(g) => {
                h.u8(1);
                g.bin_hash(h);
            }
            Self::Pattern(p) => {
                h.u8(2);
                p.bin_hash(h);
            }
        }
    }
}

impl BinHash for ResolvedGradient {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.shape.bin_hash(h);
        self.stops.bin_hash(h);
        self.linear_stops.bin_hash(h);
        self.extend.bin_hash(h);
        self.transform.bin_hash(h);
        self.color_space.bin_hash(h);
    }
}

impl BinHash for ResolvedPattern {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.source.bin_hash(h);
        self.src_rect.bin_hash(h);
        self.repeat.bin_hash(h);
        self.transform.bin_hash(h);
        self.sampling.bin_hash(h);
    }
}

impl BinHash for ResolvedPaint {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Solid(c) => {
                h.u8(0);
                c.bin_hash(h);
            }
            Self::Authoring(c) => {
                h.u8(1);
                c.bin_hash(h);
            }
            Self::Gradient(g) => {
                h.u8(2);
                g.bin_hash(h);
            }
            Self::Pattern(p) => {
                h.u8(3);
                p.bin_hash(h);
            }
        }
    }
}

impl BinHash for PathVerb {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::MoveTo(p) => {
                h.u8(0);
                p.bin_hash(h);
            }
            Self::LineTo(p) => {
                h.u8(1);
                p.bin_hash(h);
            }
            Self::QuadTo(c, p) => {
                h.u8(2);
                c.bin_hash(h);
                p.bin_hash(h);
            }
            Self::CubicTo(c1, c2, p) => {
                h.u8(3);
                c1.bin_hash(h);
                c2.bin_hash(h);
                p.bin_hash(h);
            }
            Self::Close => h.u8(4),
        }
    }
}

impl BinHash for PaintPath {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.verbs().bin_hash(h);
        self.fill_rule().bin_hash(h);
        self.start_point().bin_hash(h);
        self.current_point().bin_hash(h);
        self.shape_hint().bin_hash(h);
    }
}

impl BinHash for ResolvedPaintTextDecoration {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.line.bin_hash(h);
        self.style.bin_hash(h);
        self.color.bin_hash(h);
        self.thickness.bin_hash(h);
    }
}

impl BinHash for ResolvedPaintTextStroke {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.width.bin_hash(h);
        self.paint.bin_hash(h);
        self.join.bin_hash(h);
        self.placement.bin_hash(h);
    }
}

impl BinHash for ResolvedPaintTextEffects {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.decoration.bin_hash(h);
        self.stroke.bin_hash(h);
        self.shadows.bin_hash(h);
    }
}

impl BinHash for PaintOp {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::DrawDefault => h.u8(0),
            Self::SetTransform(m) => {
                h.u8(1);
                m.bin_hash(h);
            }
            Self::SetOpacity(o) => {
                h.u8(2);
                o.bin_hash(h);
            }
            Self::PushLayer { opacity, blend } => {
                h.u8(3);
                opacity.bin_hash(h);
                blend.bin_hash(h);
            }
            Self::PopLayer => h.u8(4),
            Self::PushMask { kind } => {
                h.u8(5);
                kind.bin_hash(h);
            }
            Self::PopMask => h.u8(6),
            Self::FillPath { path, paint } => {
                h.u8(7);
                path.bin_hash(h);
                paint.bin_hash(h);
            }
            Self::StrokePath {
                path,
                paint,
                stroke,
            } => {
                h.u8(8);
                path.bin_hash(h);
                paint.bin_hash(h);
                stroke.bin_hash(h);
            }
            Self::Shadow { path, shadow } => {
                h.u8(9);
                path.bin_hash(h);
                shadow.bin_hash(h);
            }
            Self::RoundedRect {
                rect,
                radii,
                fill,
                border,
                border_paint,
                shadow,
            } => {
                h.u8(10);
                rect.bin_hash(h);
                radii.bin_hash(h);
                fill.bin_hash(h);
                border.bin_hash(h);
                border_paint.bin_hash(h);
                shadow.bin_hash(h);
            }
            Self::Image {
                rect,
                source,
                fit,
                sampling,
                radii,
                src_rect,
                nine_slice,
                nine_slice_fill,
            } => {
                h.u8(11);
                rect.bin_hash(h);
                source.bin_hash(h);
                fit.bin_hash(h);
                sampling.bin_hash(h);
                radii.bin_hash(h);
                src_rect.bin_hash(h);
                nine_slice.bin_hash(h);
                nine_slice_fill.bin_hash(h);
            }
            Self::TextureRegionBatch {
                source,
                sampling,
                items,
            } => {
                h.u8(12);
                source.bin_hash(h);
                sampling.bin_hash(h);
                items.bin_hash(h);
            }
            Self::FillImage {
                path,
                rect,
                source,
                fit,
                sampling,
            } => {
                h.u8(13);
                path.bin_hash(h);
                rect.bin_hash(h);
                source.bin_hash(h);
                fit.bin_hash(h);
                sampling.bin_hash(h);
            }
            Self::Text {
                rect,
                content,
                paint,
                size,
                weight,
                family,
                italic,
                line_height,
                letter_spacing,
                wrap,
                max_lines,
                horizontal,
                vertical,
                effects,
            } => {
                h.u8(14);
                rect.bin_hash(h);
                content.bin_hash(h);
                paint.bin_hash(h);
                size.bin_hash(h);
                weight.bin_hash(h);
                family.bin_hash(h);
                italic.bin_hash(h);
                line_height.bin_hash(h);
                letter_spacing.bin_hash(h);
                wrap.bin_hash(h);
                max_lines.bin_hash(h);
                horizontal.bin_hash(h);
                vertical.bin_hash(h);
                effects.bin_hash(h);
            }
            Self::Icon { rect, icon, paint } => {
                h.u8(15);
                rect.bin_hash(h);
                icon.bin_hash(h);
                paint.bin_hash(h);
            }
            Self::PushClip { path } => {
                h.u8(16);
                path.bin_hash(h);
            }
            Self::PopClip => h.u8(17),
        }
    }
}

impl BinHash for PaintRecording {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.behind_children.bin_hash(h);
        self.over_children.bin_hash(h);
    }
}

// --- WidgetPaintOutput & WidgetPaintOp ---------------------------------------

impl BinHash for ComponentElevation {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.color.bin_hash(h);
        self.offset_x.bin_hash(h);
        self.offset_y.bin_hash(h);
        self.blur_radius.bin_hash(h);
        self.spread_radius.bin_hash(h);
        self.inset.bin_hash(h);
    }
}

impl BinHash for VisualRole {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bits().bin_hash(h);
    }
}

impl BinHash for RootSurfacePaint {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for WidgetRootSurface {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.background.bin_hash(h);
        self.border_color.bin_hash(h);
        self.border_width.bin_hash(h);
        self.fallback_elevation.bin_hash(h);
    }
}

impl BinHash for WidgetFloatingOverlayKind {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for WidgetFloatingOverlay {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.kind.bin_hash(h);
        self.overlay_mount.bin_hash(h);
        self.trigger_content.bin_hash(h);
    }
}

impl BinHash for WidgetModalFrame {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.surface.bin_hash(h);
        self.body.bin_hash(h);
        self.body_root.bin_hash(h);
    }
}

impl BinHash for WidgetQuad {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.rect.bin_hash(h);
        self.fill.bin_hash(h);
        self.border.bin_hash(h);
        self.corner_radius.bin_hash(h);
        self.elevation.bin_hash(h);
        self.use_parent_clips.bin_hash(h);
        self.content_image.bin_hash(h);
        self.background_image.bin_hash(h);
        self.backdrop_blur.bin_hash(h);
        self.outside_own_layer.bin_hash(h);
    }
}

impl BinHash for WidgetBatchColors {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Uniform(c) => {
                h.u8(0);
                c.bin_hash(h);
            }
            Self::Selection(c) => {
                h.u8(1);
                c.bin_hash(h);
            }
            Self::PerQuad(cs) => {
                h.u8(2);
                cs.bin_hash(h);
            }
            Self::None => h.u8(3),
        }
    }
}

impl BinHash for WidgetQuadBatch {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bounds.bin_hash(h);
        self.rects.bin_hash(h);
        self.colors.bin_hash(h);
        self.border.bin_hash(h);
        self.corner_radius.bin_hash(h);
    }
}

impl BinHash for WidgetNodeText {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(match self.bounds {
            NodeTextBounds::ContentBox => 0,
            NodeTextBounds::At(_) => 1,
        });
        if let NodeTextBounds::At(r) = self.bounds {
            r.bin_hash(h);
        }
        h.u8(self.clip as u8);
        h.u8(self.adopt as u8);
        self.style.bin_hash(h);
    }
}

impl BinHash for WidgetTextStyleOverride {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.color.bin_hash(h);
        self.font_size.bin_hash(h);
        self.font_weight.bin_hash(h);
        self.horizontal_alignment.bin_hash(h);
        self.vertical_alignment.bin_hash(h);
        self.ellipsis.bin_hash(h);
        self.wrap.bin_hash(h);
        self.max_lines.bin_hash(h);
        self.line_height.bin_hash(h);
        self.preserve_lines.bin_hash(h);
    }
}

impl BinHash for WidgetTextInherit {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for WidgetTextSpans {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for WidgetTextWriting {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        h.u8(*self as u8);
    }
}

impl BinHash for WidgetText {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bounds.bin_hash(h);
        self.content.as_str().bin_hash(h);
        self.color.bin_hash(h);
        self.font_size.bin_hash(h);
        self.font_weight.bin_hash(h);
        self.font_family.bin_hash(h);
        self.horizontal_alignment.bin_hash(h);
        self.vertical_alignment.bin_hash(h);
        self.ellipsis.bin_hash(h);
        self.wrap.bin_hash(h);
        self.max_lines.bin_hash(h);
        self.italic.bin_hash(h);
        self.underline.bin_hash(h);
        self.line_through.bin_hash(h);
        self.preserve_lines.bin_hash(h);
        self.line_height.bin_hash(h);
        self.tabular_nums.bin_hash(h);
        self.rich_text.bin_hash(h);
        self.inherit.bin_hash(h);
        self.spans.bin_hash(h);
        self.writing.bin_hash(h);
    }
}

impl BinHash for WidgetGlyph {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Icon(i) => {
                h.u8(0);
                i.bin_hash(h);
            }
            Self::Spinner { phase } => {
                h.u8(1);
                phase.bin_hash(h);
            }
        }
    }
}

impl BinHash for WidgetIcon {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bounds.bin_hash(h);
        self.glyph.bin_hash(h);
        self.color.bin_hash(h);
        self.align_to_adjacent_text.bin_hash(h);
    }
}

impl BinHash for WidgetImage {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.bounds.bin_hash(h);
        self.source.bin_hash(h);
        self.fit.bin_hash(h);
        self.sampling.bin_hash(h);
        self.corner_radius.bin_hash(h);
        self.opacity.bin_hash(h);
    }
}

impl BinHash for WidgetStroke {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.points.bin_hash(h);
        self.width.bin_hash(h);
        self.color.bin_hash(h);
        self.cap.bin_hash(h);
        self.dash.bin_hash(h);
        self.snap_hairline.bin_hash(h);
    }
}

impl BinHash for WidgetPaintOp {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        match self {
            Self::Quad(q) => {
                h.u8(0);
                q.bin_hash(h);
            }
            Self::QuadBatch(b) => {
                h.u8(1);
                b.bin_hash(h);
            }
            Self::Text(t) => {
                h.u8(2);
                t.bin_hash(h);
            }
            Self::NodeText(t) => {
                h.u8(3);
                t.bin_hash(h);
            }
            Self::Icon(i) => {
                h.u8(4);
                i.bin_hash(h);
            }
            Self::IconBatch {
                bounds,
                rects,
                icon,
                color,
            } => {
                h.u8(5);
                bounds.bin_hash(h);
                rects.bin_hash(h);
                icon.bin_hash(h);
                color.bin_hash(h);
            }
            Self::Image(i) => {
                h.u8(6);
                i.bin_hash(h);
            }
            Self::Stroke(s) => {
                h.u8(7);
                s.bin_hash(h);
            }
            Self::Vector { bounds, recording } => {
                h.u8(8);
                bounds.bin_hash(h);
                recording.bin_hash(h);
            }
            Self::CustomGpu { bounds, node } => {
                h.u8(9);
                bounds.bin_hash(h);
                node.bin_hash(h);
            }
            Self::FocusRing {
                bounds,
                color,
                extra_outset,
            } => {
                h.u8(10);
                bounds.bin_hash(h);
                color.bin_hash(h);
                extra_outset.bin_hash(h);
            }
        }
    }
}

impl BinHash for WidgetTaggedOp {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.slot.bin_hash(h);
        self.op.bin_hash(h);
        self.z_offset.bin_hash(h);
        self.min_z_index.bin_hash(h);
        self.use_parent_clips.bin_hash(h);
        self.extra_clip.bin_hash(h);
        self.in_floating_overlay.bin_hash(h);
        self.rounded_extra_clip.bin_hash(h);
        self.opacity_multiplier.bin_hash(h);
        self.local_translation.bin_hash(h);
    }
}

impl BinHash for WidgetPaintOutput {
    #[inline]
    fn bin_hash(&self, h: &mut HashAcc) {
        self.ops.bin_hash(h);
        self.role.bin_hash(h);
        self.root_paint.bin_hash(h);
        self.root_surface.bin_hash(h);
        self.presentation_pivot.bin_hash(h);
        self.floating_overlay.bin_hash(h);
        self.modal_frame.bin_hash(h);
        self.drop_hover_clip.bin_hash(h);
    }
}

// --- Public group / node entry points ---------------------------------------

pub(super) fn hash_transforms(transforms: &Shared<TransformStyle>) -> u128 {
    let mut h = HashAcc::new();
    transforms.bin_hash(&mut h);
    h.finish()
}

pub(super) fn hash_group_style(style: &LayoutStyle) -> u128 {
    let mut h = HashAcc::new();
    let paint = &style.paint;
    style.overflow_x.bin_hash(&mut h);
    style.overflow_y.bin_hash(&mut h);
    style.border_radius.bin_hash(&mut h);
    style.border_width.bin_hash(&mut h);
    style.border_sides.bin_hash(&mut h);
    paint.border_radii.bin_hash(&mut h);
    paint.filter.bin_hash(&mut h);
    paint.wide_filter_blur.bin_hash(&mut h);
    paint.mix_blend.bin_hash(&mut h);
    paint.clip_path.bin_hash(&mut h);
    paint.box_shadows.bin_hash(&mut h);
    paint.scroll_edge_fade.bin_hash(&mut h);
    h.finish()
}

pub(super) fn hash_sticky_edges(style: &LayoutStyle, viewport: Option<(f32, f32)>) -> u128 {
    let mut h = HashAcc::new();
    style.offset_top.bin_hash(&mut h);
    style.offset_right.bin_hash(&mut h);
    style.offset_bottom.bin_hash(&mut h);
    style.offset_left.bin_hash(&mut h);
    style.margin.bin_hash(&mut h);
    style.margin_top.bin_hash(&mut h);
    style.margin_right.bin_hash(&mut h);
    style.margin_bottom.bin_hash(&mut h);
    style.margin_left.bin_hash(&mut h);
    style.logical_edges.bin_hash(&mut h);
    viewport.map(|(width, _)| width).bin_hash(&mut h);
    viewport.map(|(_, height)| height).bin_hash(&mut h);
    h.finish()
}

pub(super) fn hash_layout_style_no_opacity(style: &LayoutStyle) -> u128 {
    let mut h = HashAcc::new();
    macro_rules! hash_schema {
        (
            $style_ref:ident, $h:ident;
            top { $([$top_var:ident => $top_field:ident : $top_ty:ty, ($($top_chg:tt)*), $top_sample:expr]),* $(,)? }
            groups {
                $(
                    group $group:ident : $group_ty:ty, $mode:ident($mode_arg:ident) {
                        fields { $($gf:tt)* }
                        nested { $($gn:tt)* }
                    }
                )*
            }
        ) => {{
            let LayoutStyle { $($top_field,)* $($group,)* } = $style_ref;
            $(
                if stringify!($top_field) != "opacity" {
                    $top_field.bin_hash(&mut $h);
                }
            )*
            $(
                $group.bin_hash(&mut $h);
            )*
        }};
    }
    nana_ui_core::with_layout_schema!(hash_schema; style, h);
    h.finish()
}

/// `layout` is [`hash_layout_style_no_opacity`] of the node's own style, which
/// its metadata keeps beside this.
pub(super) fn hash_extracted_non_placement(node: &ExtractedNode, layout: u128) -> u128 {
    let mut h = HashAcc::new();
    h.mix(node.id.get());
    node.kind.bin_hash(&mut h);
    h.mix(node.parent.map_or(0, StableNodeId::get));
    node.visual_parent.bin_hash(&mut h);
    node.overlay_visual_parent.bin_hash(&mut h);
    h.f32(node.scroll_offset.x);
    h.f32(node.scroll_offset.y);
    let ExtractedStyle {
        layout: style,
        text_horizontal_alignment,
        text_vertical_alignment,
        escapes_parent_clip,
    } = &node.source_style;
    h.mix(layout as u64);
    h.mix((layout >> 64) as u64);
    style.opacity.bin_hash(&mut h);
    text_horizontal_alignment.bin_hash(&mut h);
    text_vertical_alignment.bin_hash(&mut h);
    escapes_parent_clip.bin_hash(&mut h);
    node.style.bin_hash(&mut h);
    node.text.bin_hash(&mut h);
    node.text_metrics.bin_hash(&mut h);
    node.text_layout.bin_hash(&mut h);
    h.bool(node.text_preserve_lines);
    h.u32(node.z_index as u32);
    h.bool(node.focused);
    h.bool(node.editable);
    node.text_spans.bin_hash(&mut h);
    node.rich_text.bin_hash(&mut h);
    node.rich_editor.bin_hash(&mut h);
    node.glyph_presentation.bin_hash(&mut h);
    node.chrome_radii.bin_hash(&mut h);
    node.custom_render.bin_hash(&mut h);
    node.drop_hover.bin_hash(&mut h);
    node.document_text_selection.bin_hash(&mut h);
    node.document_text_selection_color.bin_hash(&mut h);
    node.compositor.bin_hash(&mut h);
    node.custom_paint.bin_hash(&mut h);
    node.widget_paint.bin_hash(&mut h);
    h.finish()
}
