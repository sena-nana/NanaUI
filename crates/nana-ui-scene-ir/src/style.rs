//! Resolved style, typography, and retained text layout IR shared by Runtime and Scene.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, LazyLock};

pub use nana_text::font::LanguageTag;
use nana_text::{TextLayout, TextLayoutId};
use nana_ui_core::{
    DominantBaselineSpec, FontFeatureSetting, FontKerningSpec, FontVariationSetting, HyphensSpec,
    LayoutStyle, LineBreakSpec, LineHeightSpec, SemanticColorRole, UI_BASE_TEXT_SIZE,
    WordBreakSpec,
};

use crate::LayoutBox;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextHorizontalAlignment {
    #[default]
    Start,
    Center,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextVerticalAlignment {
    #[default]
    Top,
    Center,
    Bottom,
}

static DEFAULT_EXTRACTED_LAYOUT_STYLE: LazyLock<Arc<LayoutStyle>> =
    LazyLock::new(|| Arc::new(LayoutStyle::default()));

/// Scene-facing projection of a node's authored `NodeStyle`: only the layout
/// properties, text alignment, and clip-escape hint the scene consumes.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedStyle {
    pub layout: Arc<LayoutStyle>,
    pub text_horizontal_alignment: TextHorizontalAlignment,
    pub text_vertical_alignment: TextVerticalAlignment,
    /// Whether this node's custom `Painter` declares `escapes_parent_clip()`.
    pub escapes_parent_clip: bool,
}

impl Default for ExtractedStyle {
    fn default() -> Self {
        Self {
            layout: Arc::clone(&DEFAULT_EXTRACTED_LAYOUT_STYLE),
            text_horizontal_alignment: TextHorizontalAlignment::default(),
            text_vertical_alignment: TextVerticalAlignment::default(),
            escapes_parent_clip: false,
        }
    }
}

/// An authored paint value a slot may carry to the scene. A theme reference
/// is not one: style resolution replaces those with the colour of the
/// node's scope, and one that reached a slot unresolved would be painted in
/// the default theme, so the slot falls back to the resolved colour.
pub fn authored_paint(paint: Option<nana_ui_core::PaintColor>) -> Option<nana_ui_core::PaintColor> {
    paint.filter(|paint| !paint.is_theme_dynamic())
}

/// `resolved` as a paint value: `authored` while `resolved` is still its
/// sRGB projection, else `resolved` itself.
pub fn in_authored_space(
    resolved: Option<[f32; 4]>,
    authored: Option<nana_ui_core::PaintColor>,
) -> Option<nana_ui_core::PaintColor> {
    let resolved = resolved?;
    Some(
        authored_paint(authored)
            .filter(|paint| paint.to_srgb() == resolved)
            .unwrap_or_else(|| resolved.into()),
    )
}

/// Cold inherited text/selection/scope attributes stored behind [`nana_ui_core::shared::Shared`]
/// so nodes leaving them default pay zero inline bytes and zero heap allocations.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct InheritedStyleExt {
    /// Author `::selection` background after inheritance. `None` uses theme accent.
    pub selection_background: Option<[f32; 4]>,
    /// Author `::selection` foreground after inheritance. `None` keeps text color.
    pub selection_color: Option<[f32; 4]>,
    pub font_features: Vec<FontFeatureSetting>,
    pub font_variations: Vec<FontVariationSetting>,
    /// CSS `text-spacing-trim`, `text-autospace`, `text-justify`,
    /// `text-wrap-style` and whether `text-align` is `justify`, after
    /// inherit; unset ones stay `None`. Read through
    /// [`InheritedStyle::used_text_typography`].
    pub text_typography: nana_ui_core::TextTypography,
    /// CSS `text-emphasis-style`, `-position` and `-color` after inherit.
    pub text_emphasis: nana_ui_core::TextEmphasis,
    /// The language text under this node is shaped in: the node's own
    /// (`lang`), else its parent's, else the application's default, else the
    /// text engine's fallback. `None` when none of them names one.
    pub language: Option<nana_text::font::LanguageTag>,
    /// Effective [`nana_ui_core::ThemeScopeId`] inherited by this node and its
    /// descendants (`ThemeScopeId::ROOT` when no ancestor has a `theme_patch`).
    pub theme_scope: nana_ui_core::ThemeScopeId,
}

nana_ui_core::shared::shared_default!(InheritedStyleExt);

/// Inherited portion of a node's resolved computed style, shared via `Arc`
/// across subtrees (including through painted containers whose own background,
/// border, or ring differs from their children).
#[derive(Debug, Clone, PartialEq)]
pub struct InheritedStyle {
    pub foreground: SemanticColorRole,
    pub color: Option<[f32; 4]>,
    pub opacity: f32,
    /// CSS `visibility` after inheritance (`visible` / `hidden`).
    pub visibility: nana_ui_core::VisibilitySpec,
    /// Self and every ancestor generate a layout box (`hidden` /
    /// `display: none` or an inactive overlay/menu branch anywhere up the chain
    /// makes this `false`). Unlike CSS
    /// `visibility`, a descendant cannot override it back to `true`.
    pub box_visible: bool,
    pub visible: bool,
    /// CSS `pointer-events` after inheritance (`auto` / `none`). `none` on
    /// every [`Self::inert`] node, whatever it specifies.
    pub pointer_events: nana_ui_core::PointerEventsSpec,
    /// This node or an ancestor is [`nana_ui_core::LayoutStyle::inert`]: it
    /// paints and animates but takes no pointer, focus or accessibility
    /// action. A descendant cannot turn it back off.
    pub inert: bool,
    /// CSS `cursor` after inheritance: the value declared by this node or its
    /// nearest ancestor that declares one, `None` when none does.
    pub cursor: Option<Arc<nana_ui_core::CursorSpec>>,
    /// CSS `user-select` after inheritance (initial `auto`).
    pub user_select: nana_ui_core::UserSelectSpec,
    /// The size text is set at: [`Self::font_size_base`] times
    /// [`Self::text_scale`].
    pub font_size: f32,
    pub font_weight: Option<u16>,
    pub italic: bool,
    pub font_family: Option<Arc<str>>,
    /// The line height text is set at. An absolute one is
    /// [`Self::line_height_base`]'s times [`Self::text_scale`]; a relative
    /// one follows [`Self::font_size`].
    pub line_height: Option<LineHeightSpec>,
    pub letter_spacing: f32,
    pub font_kerning: FontKerningSpec,
    pub word_break: WordBreakSpec,
    pub line_break: LineBreakSpec,
    pub hyphens: HyphensSpec,
    /// CSS `direction` after inherit (initial LTR).
    pub direction: nana_ui_core::DirSpec,
    /// CSS `writing-mode` after inherit (initial `horizontal-tb`).
    pub writing_mode: nana_ui_core::WritingModeSpec,
    /// CSS `text-orientation` after inherit (initial `mixed`).
    pub text_orientation: nana_ui_core::TextOrientationSpec,
    /// CSS `dominant-baseline` after inherit (initial `auto`).
    pub dominant_baseline: DominantBaselineSpec,
    /// The typography scale text under this node is set at.
    pub text_scale: f32,
    /// The font size before [`Self::text_scale`].
    pub font_size_base: f32,
    /// The line height before [`Self::text_scale`].
    pub line_height_base: Option<LineHeightSpec>,
    pub ext: nana_ui_core::shared::Shared<InheritedStyleExt>,
}

static INTERNED_DEFAULT_INHERITED: LazyLock<Arc<InheritedStyle>> =
    LazyLock::new(|| Arc::new(InheritedStyle::default()));

/// Shared default [`InheritedStyle`].
pub fn interned_default_inherited_style() -> Arc<InheritedStyle> {
    Arc::clone(&INTERNED_DEFAULT_INHERITED)
}

impl Default for InheritedStyle {
    fn default() -> Self {
        Self {
            foreground: SemanticColorRole::Text,
            color: None,
            opacity: 1.0,
            visibility: nana_ui_core::VisibilitySpec::Visible,
            box_visible: true,
            visible: true,
            pointer_events: nana_ui_core::PointerEventsSpec::Auto,
            inert: false,
            cursor: None,
            user_select: nana_ui_core::UserSelectSpec::Auto,
            font_size: UI_BASE_TEXT_SIZE,
            font_weight: None,
            italic: false,
            font_family: None,
            line_height: None,
            letter_spacing: 0.0,
            font_kerning: FontKerningSpec::Auto,
            word_break: WordBreakSpec::Normal,
            line_break: LineBreakSpec::Auto,
            hyphens: HyphensSpec::Manual,
            direction: nana_ui_core::DirSpec::Ltr,
            writing_mode: nana_ui_core::WritingModeSpec::HorizontalTb,
            text_orientation: nana_ui_core::TextOrientationSpec::Mixed,
            dominant_baseline: DominantBaselineSpec::Auto,
            text_scale: 1.0,
            font_size_base: UI_BASE_TEXT_SIZE,
            line_height_base: None,
            ext: Default::default(),
        }
    }
}

impl Deref for InheritedStyle {
    type Target = InheritedStyleExt;

    fn deref(&self) -> &Self::Target {
        &self.ext
    }
}

impl DerefMut for InheritedStyle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.ext
    }
}

impl InheritedStyle {
    /// The cursor this node shows: the inherited declaration, else `default`.
    pub fn used_cursor(&self) -> &nana_ui_core::CursorSpec {
        static DEFAULT: nana_ui_core::CursorSpec = nana_ui_core::CursorSpec::Default;
        self.cursor.as_deref().unwrap_or(&DEFAULT)
    }

    /// Whether this node or an ancestor declares a `cursor`.
    pub fn cursor_specified(&self) -> bool {
        self.cursor.is_some()
    }

    /// The writing mode and direction this node lays out in, after inheritance.
    pub fn writing_context(&self) -> nana_ui_core::WritingContext {
        nana_ui_core::WritingContext::used(self.writing_mode, self.direction, self.text_orientation)
    }

    /// The typography text under this node is laid out with.
    pub fn used_text_typography(&self) -> nana_ui_core::UsedTextTypography {
        let cjk =
            self.ext.language.as_ref().is_some_and(|language| {
                language.matches_prefix("zh") || language.matches_prefix("ja")
            });
        self.ext.text_typography.used(cjk)
    }
}

#[derive(Debug, Clone)]
pub struct ComputedStyle {
    pub inherited: Arc<InheritedStyle>,
    pub paint_colors: nana_ui_core::shared::Shared<nana_ui_core::PaintColorSlots>,
    pub background: Option<[f32; 4]>,
    pub border_color: Option<[f32; 4]>,
    /// Ring color resolved against the installed palette.
    pub ring_color: Option<[f32; 4]>,
}

impl ComputedStyle {
    /// Construct a `ComputedStyle` from the default by mutating fields in a closure.
    pub fn with(configure: impl FnOnce(&mut Self)) -> Self {
        let mut style = Self::default();
        configure(&mut style);
        style
    }

    /// The writing mode and direction this node lays out in, after inheritance.
    pub fn writing_context(&self) -> nana_ui_core::WritingContext {
        self.inherited.writing_context()
    }

    /// The typography text under this node is laid out with.
    pub fn used_text_typography(&self) -> nana_ui_core::UsedTextTypography {
        self.inherited.used_text_typography()
    }

    /// The background a slot paints: what the author wrote, in the space
    /// they wrote it, else the resolved [`Self::background`].
    pub fn background_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.background).or(self.background.map(Into::into))
    }

    /// The text colour a slot paints: what the author wrote (or the node
    /// inherited), in the space it was written, else the resolved [`Self::color`].
    pub fn text_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.color).or(self.color.map(Into::into))
    }

    /// The selection fill a slot paints.
    pub fn selection_background_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.selection_background)
            .or(self.selection_background.map(Into::into))
    }

    /// The border colour a slot paints.
    pub fn border_paint(&self) -> Option<nana_ui_core::PaintColor> {
        authored_paint(self.paint_colors.border).or(self.border_color.map(Into::into))
    }

    /// The resolved [`Self::color`] in the space the author wrote it.
    pub fn color_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.color, self.paint_colors.color)
    }

    /// The resolved [`Self::background`] in the space the author wrote it.
    pub fn background_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.background, self.paint_colors.background)
    }

    /// The resolved [`Self::border_color`] in the space the author wrote it.
    pub fn border_color_in_authored_space(&self) -> Option<nana_ui_core::PaintColor> {
        in_authored_space(self.border_color, self.paint_colors.border)
    }

    pub fn has_local_paint(&self) -> bool {
        self.background.is_some()
            || self.border_color.is_some()
            || self.ring_color.is_some()
            || (!self.paint_colors.is_shared_default() && {
                let slots = &self.paint_colors;
                slots.background.is_some()
                    || slots.border.is_some()
                    || slots.border_top.is_some()
                    || slots.border_right.is_some()
                    || slots.border_bottom.is_some()
                    || slots.border_left.is_some()
                    || slots.outline.is_some()
            })
    }

    pub fn without_local_paint(&self) -> Self {
        let paint_colors = if self.paint_colors.is_shared_default() {
            Default::default()
        } else {
            let src = &*self.paint_colors;
            nana_ui_core::PaintColorSlots {
                color: src.color,
                selection_background: src.selection_background,
                selection_color: src.selection_color,
                ..Default::default()
            }
            .into()
        };
        Self {
            inherited: Arc::clone(&self.inherited),
            paint_colors,
            background: None,
            border_color: None,
            ring_color: None,
        }
    }
}

impl Default for ComputedStyle {
    fn default() -> Self {
        Self {
            inherited: interned_default_inherited_style(),
            paint_colors: Default::default(),
            background: None,
            border_color: None,
            ring_color: None,
        }
    }
}

impl PartialEq for ComputedStyle {
    fn eq(&self, other: &Self) -> bool {
        self.background == other.background
            && self.border_color == other.border_color
            && self.ring_color == other.ring_color
            && self.paint_colors == other.paint_colors
            && (Arc::ptr_eq(&self.inherited, &other.inherited)
                || *self.inherited == *other.inherited)
    }
}

impl Deref for ComputedStyle {
    type Target = InheritedStyle;

    fn deref(&self) -> &Self::Target {
        &self.inherited
    }
}

impl DerefMut for ComputedStyle {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.inherited)
    }
}

/// Shared, cheaply cloned text; see [`nana_text::SharedText`].
pub type TextValue = nana_text::SharedText;

/// Text a node shows or a shaper measures.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextContent {
    pub value: TextValue,
}

impl TextContent {
    pub fn new(value: impl Into<TextValue>) -> Self {
        Self {
            value: value.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    /// First-line ascent in CSS px (line box top to alphabetic baseline).
    /// `None` = layout falls back to [`nana_ui_core::TEXT_APPROX_ASCENT_EM`].
    pub ascent: Option<f32>,
}

/// The ascent and descent of a style's own face, in CSS px at the style's font size.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FontStrut {
    pub ascent: f32,
    pub descent: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct TextShapeConstraints {
    pub max_width: Option<f32>,
    pub max_height: Option<f32>,
    pub wrap: bool,
    pub ellipsis: bool,
    pub max_lines: Option<u16>,
    pub shaping: TextShaping,
    pub preserve_lines: bool,
    pub wrap_break: nana_ui_core::TextWrapBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextShaping {
    #[default]
    Auto,
    Advanced,
}

/// A plain text node's retained `nana-text` layout as extraction hands it to
/// the scene: the node's generational handle, and the immutable layout it
/// named when extracted.
#[derive(Debug, Clone)]
pub struct RetainedTextLayout {
    pub id: TextLayoutId,
    pub layout: Arc<TextLayout>,
}

impl PartialEq for RetainedTextLayout {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && Arc::ptr_eq(&self.layout, &other.layout)
    }
}

/// Shared physical text anchor. Layout parts and the painter consume the same
/// vertical alignment; they do not independently adjust labels or atomic nodes.
pub fn text_layout_origin(
    bounds: LayoutBox,
    vertical: TextVerticalAlignment,
    height: f32,
) -> [f32; 2] {
    [
        bounds.x,
        match vertical {
            TextVerticalAlignment::Top => bounds.y,
            TextVerticalAlignment::Center => bounds.y + (bounds.height - height) * 0.5,
            TextVerticalAlignment::Bottom => bounds.y + bounds.height - height,
        },
    ]
}

/// The line of `layout` a caret at `byte` sits on.
pub fn text_layout_line_of(layout: &TextLayout, byte: usize) -> Option<usize> {
    let lines = &layout.lines;
    if lines.is_empty() {
        return None;
    }
    let mut found = 0;
    for (index, line) in lines.iter().enumerate() {
        if line.source.start <= byte {
            found = index;
        }
        if byte < line.source.end {
            break;
        }
    }
    Some(found)
}

/// Where a caret at `byte` draws, as `(x, top, height)` in layout space.
/// The scene draws the editor's caret with this, from the retained layout.
pub fn rich_editor_caret_box(layout: &TextLayout, byte: usize) -> Option<(f32, f32, f32)> {
    let line = text_layout_line_of(layout, byte)?;
    let caret = nana_text::CaretPosition::new(byte, nana_text::Affinity::Downstream, line as u32);
    let geometry = layout.caret_geometry(caret).or_else(|| {
        layout.caret_geometry(nana_text::CaretPosition::new(
            byte,
            nana_text::Affinity::Upstream,
            line as u32,
        ))
    })?;
    Some((geometry.x_px, geometry.top_y_px, geometry.height_px))
}
