//! What a tooltip has to say for a node of its own accord
//! (`AppContext::sync_tip_hover`): why it cannot be used, and the single-line
//! text it could not show in full.
//!
//! The text is read from what the node paints, so a control needs no list of its texts:
//! it only says it wants this ([`crate::VisualRole::TELLS_CUT_TEXT`]).

use std::sync::Arc;

use super::*;

/// How much wider than its box a text still counts as shown in full: a box
/// sized to its text can round to less than it.
const SLACK: f32 = 0.5;

impl UiWorld {
    /// Whether `id` may have something of its own to tell; what it has right
    /// now is [`Self::tip_text`].
    pub(crate) fn tells_tip(&self, id: StableNodeId) -> bool {
        self.tells_cut_text(id) || self.disabled_reason(id).is_some()
    }

    /// What `id` has to tell: why it cannot be used, unless it takes the
    /// pointer and so can, then the text it cut short.
    pub(crate) fn tip_text(&self, id: StableNodeId) -> Vec<Arc<str>> {
        let mut told = Vec::new();
        if !self.record(id).interaction.pointer_events {
            told.extend(self.effective_disabled_reason(id).cloned());
        }
        if self.tells_cut_text(id) {
            told.extend(self.cut_text(id));
        }
        told
    }

    /// Whether `id` tells what it could not show in full.
    pub(crate) fn tells_cut_text(&self, id: StableNodeId) -> bool {
        self.widget_visual_ref(id)
            .is_some_and(|visual| visual.is(crate::VisualRole::TELLS_CUT_TEXT))
    }

    /// The whole of each single-line text `id` draws cut short or leaves out
    /// for lack of room, in the order it draws them: its own, then those of
    /// the boxes inside it that take no pointer of their own.
    pub(crate) fn cut_text(&self, id: StableNodeId) -> Vec<Arc<str>> {
        let mut found = Vec::new();
        let mut open = vec![id];
        while let Some(node) = open.pop() {
            self.own_cut_text(node, &mut found);
            open.extend(self.child_ids(node).iter().rev().copied().filter(|child| {
                !self.record(*child).interaction.pointer_events
                    && self.overlay_host(*child).is_none()
                    && self.layout_box(*child).is_some()
                    && self
                        .computed_style(*child)
                        .is_some_and(|style| style.box_visible && style.visible)
            }));
        }
        found
    }

    fn own_cut_text(&self, id: StableNodeId, found: &mut Vec<Arc<str>>) {
        let Some(style) = self.computed_style(id) else {
            return;
        };
        // Not laid out, it draws nothing yet.
        if !self
            .layout_box(id)
            .is_some_and(|layout| layout.width > 0.0 && layout.height > 0.0)
        {
            return;
        }
        let node_text = self.extracted_text(id).filter(|text| !text.is_empty());
        let mut add = |text: &str| {
            if !text.trim().is_empty() && !found.iter().any(|known| **known == *text) {
                found.push(text.into());
            }
        };
        let measure = self.chrome_text_measure(id);
        let layout = &self.record(id).resolved_layout;
        let one_line = layout.text_overflow_ellipsis && !layout.text_wraps();
        // The node's own run as it was shaped, where it was: with its
        // ellipsis, or whole for a control that cuts it as it paints.
        let node_cut = |width: f32| match self.text_layout(id) {
            Some((_, shaped)) => {
                shaped
                    .overflow
                    .contains(nana_text::OverflowFlags::ELLIPSIZED)
                    || shaped.bounds.width > width + SLACK
            }
            None => node_text.is_some_and(|text| {
                measure.width(text, style.font_size, style.font_weight) > width + SLACK
            }),
        };
        let Some(content) = self.component_content_box(id) else {
            return;
        };
        let Some(visual) = self.widget_visual_ref(id) else {
            if one_line && let Some(text) = node_text.filter(|_| node_cut(content.width)) {
                add(text);
            }
            return;
        };
        let Some(paint) = self.page_widget_paint(id, visual, style) else {
            return;
        };
        for tagged in &paint.ops {
            match &tagged.op {
                crate::WidgetPaintOp::NodeText(run) => {
                    let single = run
                        .style
                        .as_ref()
                        .map_or(one_line, |style| style.ellipsis && !style.wrap);
                    let width = match run.bounds {
                        crate::NodeTextBounds::At(bounds) => bounds.width,
                        crate::NodeTextBounds::ContentBox => content.width,
                    };
                    if let Some(text) = node_text.filter(|_| single && node_cut(width)) {
                        add(text);
                    }
                }
                crate::WidgetPaintOp::Text(run) if run.ellipsis && !run.wrap => {
                    let text = run.content.as_str();
                    let width = measure.width(text, run.font_size, run.font_weight);
                    if width > run.bounds.width + SLACK {
                        add(text);
                    }
                }
                _ => {}
            }
        }
        if let Some(text) = visual.left_out_text(self, id) {
            add(&text);
        }
    }
}
