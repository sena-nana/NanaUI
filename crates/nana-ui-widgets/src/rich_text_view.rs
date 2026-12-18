//! `RichTextView`: a text node showing an application-owned [`RichText`].
//!
//! The value is the application's: this component holds a clone, and
//! projecting it is one `SetRichText` when the value changed and nothing
//! when it did not. What a change costs is decided by the tier it touches
//! (see [`MutationQueue::set_rich_text`]): restyling a word's colour,
//! outline, shadow or decoration repaints the node without shaping or laying
//! it out; changing a span's size or font reshapes it and grows its line.
//!
//! It is a plain text node underneath, so measurement, wrapping, ellipsis,
//! selection and accessibility are the ones [`nana_ui_runtime::Text`] has. Its
//! accessible name is the text without styling.

use std::sync::Arc;

use nana_ui_core::RichText;

use nana_ui_runtime::__framework::view_components::project_common;
use nana_ui_runtime::{
    AccessibilityRole, AccessibilityState, ComponentView, InteractionState, MutationQueue,
    NodeKind, NodeStyle, StableNodeId, UiWorld,
};

/// Rich text on a plain text node: one string, styled by range.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RichTextView {
    pub value: RichText,
    /// Painted, but omitted from accessibility projection.
    pub decorative: bool,
    pub style: NodeStyle,
    /// Glyph presentation the node starts with (see [`Self::presentation`]).
    pub presentation: Option<nana_ui_core::GlyphPresentation>,
}

impl RichTextView {
    pub fn new(value: impl Into<RichText>) -> Self {
        Self {
            value: value.into(),
            decorative: false,
            style: NodeStyle::default(),
            presentation: None,
        }
    }

    /// Present the glyphs from the moment the node is shown: `effects` is
    /// the table the spans' `effect` indices name. The reveal's `start` is
    /// replaced by the document clock when the node is first projected with
    /// this presentation, so a view built for a new line starts its
    /// typewriter on the frame it appears — no frame of the whole text
    /// first, and no round trip through [`RichTextView::set_presentation`].
    /// Projecting an equal presentation again (ignoring `start`) keeps the
    /// running one.
    pub fn presentation(
        mut self,
        effects: impl Into<std::sync::Arc<[nana_ui_core::GlyphEffect]>>,
        reveal: Option<nana_ui_core::RevealSchedule>,
    ) -> Self {
        self.presentation = Some(nana_ui_core::GlyphPresentation::new(effects, reveal));
        self
    }

    /// Like presentation, with a chain of composable effects per span index.
    pub fn presentation_chains(
        mut self,
        chains: impl Into<Arc<[nana_ui_core::GlyphEffectChain]>>,
        reveal: Option<nana_ui_core::RevealSchedule>,
    ) -> Self {
        self.presentation = Some(nana_ui_core::GlyphPresentation::chains(chains, reveal));
        self
    }

    /// Replace the value. A clone of a value the node already shows is
    /// recognised and costs nothing.
    pub fn value(mut self, value: impl Into<RichText>) -> Self {
        self.value = value.into();
        self
    }

    /// Keep the glyphs visible while omitting this text from the
    /// accessibility tree (`aria-hidden="true"`).
    pub const fn decorative(mut self) -> Self {
        self.decorative = true;
        self
    }

    pub fn style(mut self, style: NodeStyle) -> Self {
        self.style = style;
        self
    }

    /// The node's own font size in logical px: what every span that does
    /// not set one is drawn at. Unlike [`nana_ui_runtime::Text::font_size`] it does not
    /// pin the line box to an absolute height, so a larger span grows its
    /// line.
    pub fn font_size(mut self, size: f32) -> Self {
        Arc::make_mut(&mut self.style.layout).font_size = Some(size);
        self
    }

    /// The node's own font family list (CSS `font-family` syntax).
    pub fn font_family(mut self, family: impl Into<String>) -> Self {
        Arc::make_mut(&mut self.style.layout).text_ext.font_family = Some(family.into());
        self
    }

    /// Semantic foreground role of the text a span does not colour.
    pub fn color(mut self, role: nana_ui_core::SemanticColorRole) -> Self {
        self.style.set_foreground(Some(role));
        self
    }

    /// Line height as a multiple of each run's own size.
    pub fn line_height(mut self, ratio: f32) -> Self {
        Arc::make_mut(&mut self.style.layout).line_height =
            Some(nana_ui_core::LineHeightSpec::Relative(ratio));
        self
    }

    pub fn width(mut self, width: nana_ui_core::LengthSpec) -> Self {
        Arc::make_mut(&mut self.style.layout).width = Some(width);
        self
    }

    pub fn max_width(mut self, max_width: nana_ui_core::LengthSpec) -> Self {
        Arc::make_mut(&mut self.style.layout).max_width = Some(max_width);
        self
    }

    /// Keeps the text on one line.
    pub fn nowrap(mut self, nowrap: bool) -> Self {
        Arc::make_mut(&mut self.style.layout).white_space = if nowrap {
            nana_ui_core::WhiteSpaceSpec::Nowrap
        } else {
            nana_ui_core::WhiteSpaceSpec::Normal
        };
        self
    }
}

impl RichTextView {
    /// Present a rich text node's glyphs: `effects` is the table its spans'
    /// `effect` indices name, `reveal` the typewriter schedule. Presentation
    /// only: it shapes, lays out and rasterizes nothing and rebuilds no glyph
    /// instance; frames are requested only while something still moves.
    pub fn set_presentation(
        cx: &mut nana_ui_runtime::AppContext,
        node: impl Into<StableNodeId>,
        effects: impl Into<Arc<[nana_ui_core::GlyphEffect]>>,
        reveal: Option<nana_ui_core::RevealSchedule>,
    ) -> Result<(), nana_ui_runtime::FrameworkError> {
        let mut queue = MutationQueue::new();
        queue.set_glyph_presentation(
            node.into(),
            Some(nana_ui_core::GlyphPresentation::new(effects, reveal)),
        );
        nana_ui_runtime::__framework::cx_commit_mutations(cx, queue).map(|_| ())
    }

    /// Set composable effects without text shaping or layout work.
    pub fn set_presentation_chains(
        cx: &mut nana_ui_runtime::AppContext,
        node: impl Into<StableNodeId>,
        chains: impl Into<Arc<[nana_ui_core::GlyphEffectChain]>>,
        reveal: Option<nana_ui_core::RevealSchedule>,
    ) -> Result<(), nana_ui_runtime::FrameworkError> {
        let mut queue = MutationQueue::new();
        queue.set_glyph_presentation(
            node.into(),
            Some(nana_ui_core::GlyphPresentation::chains(chains, reveal)),
        );
        nana_ui_runtime::__framework::cx_commit_mutations(cx, queue).map(|_| ())
    }

    /// Stop presenting a node's glyphs.
    pub fn clear_presentation(
        cx: &mut nana_ui_runtime::AppContext,
        node: impl Into<StableNodeId>,
    ) -> Result<(), nana_ui_runtime::FrameworkError> {
        let mut queue = MutationQueue::new();
        queue.set_glyph_presentation(node.into(), None);
        nana_ui_runtime::__framework::cx_commit_mutations(cx, queue).map(|_| ())
    }
}

impl ComponentView for RichTextView {
    const TYPE_ID: Option<&'static str> =
        Some(crate::component_descriptors::RICH_TEXT_VIEW.type_id);

    fn share_layouts(
        &mut self,
        share: &mut dyn FnMut(&mut std::sync::Arc<nana_ui_core::LayoutStyle>),
    ) {
        share(&mut self.style.layout);
    }

    fn node_kind(&self) -> NodeKind {
        NodeKind::Text
    }

    fn project(&self, id: StableNodeId, world: &UiWorld, mutations: &mut MutationQueue) {
        if world.inline_content(id).as_ref()
            != Some(&nana_ui_runtime::InlineContent::from(self.value.clone()))
        {
            mutations.set_rich_text(id, self.value.clone());
        }
        if let Some(wanted) = &self.presentation {
            let running = world.glyph_presentation(id).is_some_and(|current| {
                let mut normalized = current.transitions.clone();
                for (a, b) in [
                    (&mut normalized.entrance, &wanted.transitions.entrance),
                    (&mut normalized.exit, &wanted.transitions.exit),
                ] {
                    if let (Some(a), Some(b)) = (a, b) {
                        a.start = b.start;
                    }
                }
                if normalized.freeze_reveal.is_some() && wanted.transitions.freeze_reveal.is_some()
                {
                    normalized.freeze_reveal = wanted.transitions.freeze_reveal;
                }
                normalized == wanted.transitions
                    && current.effects == wanted.effects
                    && current.effect_chains == wanted.effect_chains
                    && match (&current.reveal, &wanted.reveal) {
                        (None, None) => true,
                        (Some(a), Some(b)) => {
                            a.at_s == b.at_s && a.limit == b.limit && a.intro == b.intro
                        }
                        _ => false,
                    }
            });
            if !running {
                let mut presentation = wanted.clone();
                if let Some(reveal) = &mut presentation.reveal {
                    reveal.start = world.animation_now();
                }
                for mask in [
                    &mut presentation.transitions.entrance,
                    &mut presentation.transitions.exit,
                ]
                .into_iter()
                .flatten()
                {
                    mask.start = world.animation_now().saturating_add(mask.start);
                }
                if let Some(at) = &mut presentation.transitions.freeze_reveal {
                    *at = world.animation_now().saturating_add(*at);
                }
                mutations.set_glyph_presentation(id, Some(presentation));
            }
        }
        project_common(
            id,
            world,
            mutations,
            &self.style,
            InteractionState {
                pointer_events: false,
                focusable: false,
            },
            AccessibilityState {
                role: AccessibilityRole::Text,
                hidden: self.decorative,
                ..AccessibilityState::default()
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_core::{PaintColor, RichSpanStyle};
    use nana_ui_runtime::{AppContext, DocumentId};

    #[test]
    fn projecting_the_same_value_again_commits_nothing() {
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let rich = RichText::new("hello world").with_span(
            6..11,
            RichSpanStyle::new().color(PaintColor::srgb([1.0, 0.0, 0.0, 1.0])),
        );
        let view = cx
            .create_component(document, RichTextView::new(rich.clone()))
            .unwrap();
        let id = view.stable_id();
        assert_eq!(cx.world().text(id), Some("hello world"));
        assert_eq!(cx.world().rich_text(id), Some(&rich));
        let generation = cx.world().generation();
        cx.set_component(view, RichTextView::new(rich.clone()))
            .unwrap();
        assert_eq!(
            cx.world().generation(),
            generation,
            "an equal value is not a mutation"
        );
        let recolored = rich.with_span(
            6..11,
            RichSpanStyle::new().color(PaintColor::srgb([0.0, 0.0, 1.0, 1.0])),
        );
        cx.set_component(view, RichTextView::new(recolored.clone()))
            .unwrap();
        assert_eq!(cx.world().rich_text(id), Some(&recolored));
    }

    #[test]
    fn a_presentation_starts_when_projected_and_survives_reprojection() {
        use nana_ui_core::{GlyphEffect, RevealSchedule};
        let mut cx = AppContext::new();
        let document = DocumentId::new(1).unwrap();
        let effects: std::sync::Arc<[GlyphEffect]> = std::sync::Arc::from([GlyphEffect::wave(2.0)]);
        let reveal = RevealSchedule::new(std::time::Duration::from_secs(999), vec![0.0, 0.1]);
        let make = || {
            RichTextView::new(RichText::new("hi"))
                .presentation(effects.clone(), Some(reveal.clone()))
        };
        let view = cx.create_component(document, make()).unwrap();
        let id = view.stable_id();
        let shown = cx
            .world()
            .glyph_presentation(id)
            .cloned()
            .expect("presented");
        assert_eq!(shown.effects, effects);
        let start = shown.reveal.as_ref().unwrap().start;
        assert_eq!(
            start,
            cx.world().animation_now(),
            "start is the clock, not the builder's"
        );
        let generation = cx.world().generation();
        cx.set_component(view, make()).unwrap();
        assert_eq!(
            cx.world().generation(),
            generation,
            "an equal presentation keeps running"
        );
    }

    #[test]
    fn the_registered_tag_builds_the_component() {
        let mut cx = AppContext::new();
        crate::register_builtins(&mut cx);
        assert_eq!(
            cx.resolve_component_tag("rich-text")
                .map(nana_ui_runtime::ComponentTypeId::as_str),
            Some("nana.rich-text")
        );
    }
}
