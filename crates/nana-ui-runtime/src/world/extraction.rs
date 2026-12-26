//! Committed node projection into Scene input.

use super::*;

impl UiWorld {
    /// The node's own `z-index`: its level among the boxes of the stacking
    /// context it sits in, 0 for `auto`.
    ///
    /// It is never an ancestor's. An ancestor with a `z-index` opens a
    /// stacking context ([`crate::scene_contract::forms_stacking_context`]); Scene and the hit
    /// order place it, with everything it holds, by its own `z-index`, and
    /// order what it holds inside it by theirs. Taking the ancestor's value
    /// would put every `auto` box it holds above a sibling with a smaller
    /// `z-index` (a floating pane at `z-index: 11` covering its own resize
    /// handles at `z-index: 1`).
    ///
    /// Besides the style, the content of an open triggered menu sits at
    /// [`crate::popover::MENU_OVERLAY_Z_INDEX`] and a live reorder preview at
    /// its drag level.
    pub(in crate::world) fn own_z_index(&self, id: StableNodeId) -> i32 {
        let previews = self.motion.attachments.values().any(|att| !att.is_empty());
        if self.invalidation.z_index_nodes == 0 && !previews {
            return 0;
        }
        let z = self
            .nodes
            .get(id)
            .and_then(|record| record.style.layout.z_index)
            .or_else(|| {
                self.parent_triggered_overlay(id)
                    .map(|_| crate::popover::MENU_OVERLAY_Z_INDEX)
            });
        let z = z.or_else(|| self.reorder_preview_z_index(id));
        z.unwrap_or(0)
    }
}

impl UiWorld {
    /// Write the installed palette's paint colours over `style`, `id`'s
    /// resolved style from before a palette-only theme switch, which
    /// re-resolves no style. Returns the text colour.
    fn repaint_style(
        &self,
        id: StableNodeId,
        style: &mut Arc<ComputedStyle>,
        inherited_color: Option<[f32; 4]>,
    ) -> Option<[f32; 4]> {
        let model = self.node_style_model(id);
        let (foreground, color, background, border_color) =
            self.palette_paint_colors(id, inherited_color, model);
        let ring_color = self.palette_ring_color(id, model);
        if style.foreground != foreground || style.color != color {
            let inherited = Arc::make_mut(&mut Arc::make_mut(style).inherited);
            inherited.foreground = foreground;
            inherited.color = color;
        }
        if style.background != background
            || style.border_color != border_color
            || style.ring_color != ring_color
        {
            let computed = Arc::make_mut(style);
            computed.background = background;
            computed.border_color = border_color;
            computed.ring_color = ring_color;
        }
        let resolved_layout = &self.record(id).resolved_layout;
        if resolved_layout.has_dynamic_paint_colors() || !style.paint_colors.is_shared_default() {
            let mut slots = (*resolved_layout.paint_colors).clone();
            if let Some(c) = color
                && slots.color.is_none()
                && style.paint_colors.color.is_some()
            {
                slots.color = Some(nana_ui_core::PaintColor::srgb(c));
            }
            slots.resolve_theme(model);
            if *style.paint_colors != slots {
                Arc::make_mut(style).paint_colors = slots.into();
            }
        }
        color
    }

    /// `id`'s resolved style in the installed palette: what extraction
    /// paints it with.
    pub(super) fn painted_style(&self, id: StableNodeId) -> Option<Arc<ComputedStyle>> {
        let node = self.nodes.get(id)?;
        let mut style = Arc::clone(&node.resolved.0);
        if node.resolved.1 == 0
            || (node.resolved.1 != self.resolved_palette_epoch()
                && self
                    .invalidation
                    .theme_state
                    .pending_theme_eval
                    .contains_key(&id))
        {
            let inherited_color = self.inherited_palette_color(node.hierarchy.parent);
            self.repaint_style(id, &mut style, inherited_color);
        }
        Some(style)
    }

    pub(super) fn extract_node_memo(
        &self,
        id: StableNodeId,
        memo: &mut AncestorMemo,
    ) -> Option<ExtractedNode> {
        if !self.presence_live_memo(id, memo) {
            return None;
        }
        let (
            mut style,
            resolved_epoch,
            parent,
            kind,
            has_text,
            source_style,
            resolved_layout,
            hierarchy_parent,
            hierarchy_children,
            scroll_offset,
            text,
            text_metrics,
            document,
            layout_padding,
            preserve_newlines,
            local_layout,
            layout_frame,
        ) = {
            let node = self.nodes.get(id)?;
            let kind = Arc::clone(&node.kind);
            let has_text = matches!(kind.as_ref(), NodeKind::Text) || node.has_text;
            (
                Arc::clone(&node.resolved.0),
                node.resolved.1,
                node.hierarchy.parent,
                kind,
                has_text,
                node.style.clone(),
                Arc::clone(&node.resolved_layout),
                node.hierarchy.parent,
                Arc::clone(&node.hierarchy.children),
                self.nodes.scroll_offset(id),
                has_text.then(|| {
                    let content = self.nodes.text_content(id);
                    // The scene, and whatever dumps it, never holds a secret.
                    if self.nodes.has_text_inputs() && self.text_input_is_secure(id) {
                        TextContent {
                            value: crate::text_editing::mask_text(&content.value).into(),
                        }
                    } else {
                        content.clone()
                    }
                }),
                has_text.then(|| self.nodes.text_metrics(id)),
                node.document,
                self.nodes.layout_padding(id),
                node.style.layout.white_space.preserve_newlines(),
                self.nodes.local_layout(id),
                self.nodes.layout_frame(id),
            )
        };
        let layout = self.component_layout_box(id)?;
        if resolved_epoch == 0
            || (resolved_epoch != self.resolved_palette_epoch()
                && self
                    .invalidation
                    .theme_state
                    .pending_theme_eval
                    .contains_key(&id))
        {
            let inherited_color = parent.and_then(|parent| {
                memo.color
                    .get(&parent)
                    .copied()
                    .or_else(|| self.inherited_palette_color(Some(parent)))
            });
            if let Some(color) = self.repaint_style(id, &mut style, inherited_color) {
                memo.color.insert(id, color);
            }
        }
        // The colours this node paints in: the active scope theme under its
        // colour scope.
        let model = self.node_style_model(id);
        if !self.inline_presentation_visible_memo(id, memo) {
            let style = Arc::make_mut(&mut style);
            style.visible = false;
            style.box_visible = false;
        }
        if let Some((busy, _, is_confirm)) = self.confirm_action_effect(id)
            && busy
            && !is_confirm
        {
            // Both forms of the colour: a painter handed the slot draws in it
            // before the resolved one.
            let muted = model.palette.muted.as_rgba_array();
            let style = Arc::make_mut(&mut style);
            style.color = Some(muted);
            style.paint_colors.color = Some(nana_ui_core::PaintColor::srgb(muted));
        }
        let widget_paint = if self.nodes.has_widget_visuals() {
            self.nodes
                .widget_visual(id)
                .and_then(|visual| self.local_widget_paint(id, visual, style.as_ref()))
        } else {
            None
        };
        // The style's painter is already in hand; only a tree someone set a
        // painter on apart from the style pays a lookup.
        let painter = if self.invalidation.painter_overrides.is_empty() {
            source_style.painter.as_ref()
        } else {
            self.invalidation
                .painter_overrides
                .get(&id)
                .or(source_style.painter.as_ref())
        };
        let escapes_parent_clip =
            painter.is_some_and(|painter| painter.painter().escapes_parent_clip());
        let custom_paint = painter.map(|painter| self.custom_paint(id, painter, layout));
        let mut source_style = ExtractedStyle {
            layout: self.motion_layout(id, &resolved_layout),
            text_horizontal_alignment: source_style.text_horizontal_alignment,
            text_vertical_alignment: source_style.text_vertical_alignment,
            escapes_parent_clip,
        };
        let overlay_bg = self.presentation_color_overlay(id, crate::AnimatableProperty::Background);
        let overlay_fg = self.presentation_color_overlay(id, crate::AnimatableProperty::Color);
        // A role in a colour slot is what the component's own painting reads; a
        // widget that paints its own surface must not have it laid over its
        // whole box as well. A colour the author wrote is no role, and stays.
        let own_role = |slot: Option<nana_ui_core::PaintColor>| {
            matches!(slot, Some(nana_ui_core::PaintColor::ThemeRole { .. }))
                && widget_paint
                    .as_deref()
                    .is_some_and(|paint| paint.root_paint == crate::RootSurfacePaint::CssOnly)
        };
        let own_background = own_role(source_style.layout.paint_colors.background);
        let own_border = own_role(source_style.layout.paint_colors.border);
        if source_style.layout.has_dynamic_paint_colors()
            || overlay_bg.is_some()
            || overlay_fg.is_some()
        {
            let layout_mut = Arc::make_mut(&mut source_style.layout);
            if !style.paint_colors.has_dynamic_theme() {
                layout_mut.apply_pre_resolved_paint_colors(&style.paint_colors);
                if layout_mut.has_dynamic_paint() {
                    layout_mut.resolve_theme_paint(model);
                }
            } else if layout_mut.has_dynamic_paint_colors() {
                layout_mut.resolve_theme_colors(model);
            }
            if own_background {
                layout_mut.paint_colors.background = None;
            }
            if own_border {
                layout_mut.paint_colors.border = None;
            }
            // A background paint colour is CSS surface paint to the Scene: it
            // draws the root quad even under `RootSurfacePaint::CssOnly`. A widget
            // that paints its own surface (a range's fill and thumb) takes the
            // animated colour from its computed style instead, so a hover
            // fade must not lay that colour over its whole box for the
            // length of the fade. One the author gave a background keeps it.
            let widget_owns_surface = widget_paint
                .as_deref()
                .is_some_and(|paint| paint.root_paint != crate::RootSurfacePaint::Style);
            if let Some(bg) = overlay_bg
                && (!widget_owns_surface || layout_mut.paint_colors.background.is_some())
            {
                layout_mut.paint_colors.background = Some(nana_ui_core::PaintColor::srgb(bg));
            }
            if let Some(fg) = overlay_fg {
                layout_mut.paint_colors.color = Some(nana_ui_core::PaintColor::srgb(fg));
            }
        }
        // Open menu content is viewport-fixed for layout and hit testing; the
        // Scene must paint it so too, or the trigger's clips and stacking
        // groups cut the card that was laid out above them.
        self.triggered_overlay_layout(id, &mut source_style.layout);
        // Scene receives the layout-resolved padding; it must not resolve %
        // against the painted node's own width. Authored world style stays intact.
        // With no length animation, used padding is the layout pass value or
        // the resolved style itself, so an unset pass cannot disagree.
        let padding = if !self.has_layout_length_overlays() {
            layout_padding
        } else {
            Some(self.used_layout_padding(id))
        };
        if let Some(padding) = padding
            && source_style
                .layout
                .resolved_padding_against(Some(layout.width))
                != padding
        {
            let layout = Arc::make_mut(&mut source_style.layout);
            layout.padding = None;
            if !layout.logical_edges.is_shared_default() {
                layout.logical_edges.padding = Default::default();
            }
            layout.padding_top = Some(nana_ui_core::LengthSpec::Px(padding.top));
            layout.padding_right = Some(nana_ui_core::LengthSpec::Px(padding.right));
            layout.padding_bottom = Some(nana_ui_core::LengthSpec::Px(padding.bottom));
            layout.padding_left = Some(nana_ui_core::LengthSpec::Px(padding.left));
        }
        // The Scene gets the transform in pixels too, its lengths of the box
        // and the viewport taken here.
        if source_style
            .layout
            .transforms
            .relative_translation
            .is_some()
        {
            let transform = source_style.layout.resolved_transform(
                layout.width,
                layout.height,
                self.transform_viewport_for(id, &source_style.layout),
            );
            let transforms = &mut Arc::make_mut(&mut source_style.layout).transforms;
            transforms.transform = transform;
            transforms.relative_translation = None;
        }
        let editable = self.nodes.has_text_inputs() && self.nodes.text_input(id).is_some();
        let document_selection = self
            .text
            .document_text_selections
            .get(&document)
            .filter(|selection| selection.node == id && !selection.is_empty());
        let mut text_spans = if has_text || editable {
            self.extracted_text_spans(id)
        } else {
            Vec::new()
        };
        let selection_color = style
            .paint_colors
            .selection_color
            .or(style.selection_color.map(nana_ui_core::PaintColor::srgb));
        if let (Some(selection), Some(color)) = (document_selection, selection_color) {
            let (start, end) = selection.ordered();
            text_spans = merge_inlay_glyph_spans_with_paint(text_spans, &[(start, end)], color);
        }
        if editable && let Some(color) = selection_color {
            let editor_selections = self.editor_selection_display_spans(id);
            if !editor_selections.is_empty() {
                text_spans =
                    merge_inlay_glyph_spans_with_paint(text_spans, &editor_selections, color);
            }
        }
        let document_text_selection = document_selection
            .map(|selection| selection.lines.clone())
            .unwrap_or_default();
        let document_text_selection_color = style
            .paint_colors
            .selection_background
            .map(nana_ui_core::PaintColor::to_srgb)
            .or(style.selection_background)
            .unwrap_or_else(|| model.palette.accent_soft.as_rgba_array());
        // Only while the node still shows that value's text: spans over other
        // bytes would paint the wrong characters.
        let rich_text = has_text
            .then(|| self.nodes.rich_text(id))
            .flatten()
            .filter(|rich| {
                text.as_ref()
                    .is_some_and(|text| text.value.as_str() == rich.text())
            })
            .cloned();
        let visual_parent = if let Some(mount) = self.overlay_mount(id) {
            Some(self.resolve_overlay_mount(id, mount))
        } else {
            self.parent_triggered_overlay_id(id)
                .map(crate::VisualParent::Overlay)
        };
        let overlay_visual_parent = self
            .widget_visual_ref(id)
            .and_then(crate::WidgetVisualHandle::overlay_mount)
            .map(|mount| self.resolve_overlay_mount(id, mount));
        Some(ExtractedNode {
            extracted_layout: self.extracted_layout(id),
            id,
            kind,
            parent: hierarchy_parent,
            visual_parent,
            overlay_visual_parent,
            children: hierarchy_children,
            layout,
            local_layout,
            layout_frame,
            scroll_offset: self.rich_editor_scroll_offset(id).unwrap_or(scroll_offset),
            z_index: self.own_z_index(id),
            source_style,
            style,
            text,
            text_metrics,
            text_layout: has_text
                .then(|| self.text_layout(id))
                .flatten()
                .map(|(id, layout)| crate::RetainedTextLayout {
                    id,
                    layout: Arc::clone(layout),
                }),
            // Not gated on `has_text`: an editor's displayed value is built
            // by its presentation, not held in `text`, and it is exactly the
            // node whose newlines must survive.
            text_preserve_lines: if self.nodes.has_widget_visuals()
                || self.nodes.has_text_inputs()
                || self.nodes.rich_editor_marks(id).is_some()
            {
                self.text_preserves_lines(id)
            } else {
                preserve_newlines
            },
            // Paint's question, so paint's answer: a control put into focus
            // by a click is focused and does not draw a ring about it.
            focused: self.focus_visible(document) == Some(id),
            editable,
            text_spans,
            rich_text,
            // The caret shows only on the focused editor, and not in the
            // hidden half of its blink; its selection stays visible either
            // way.
            glyph_presentation: self.nodes.glyph_presentation(id).cloned(),
            rich_editor: self.nodes.rich_editor_marks(id).map(|marks| {
                let mut marks = marks.clone();
                if self.focused(document) != Some(id) || self.caret_hidden(id) {
                    marks.caret = None;
                }
                marks
            }),
            widget_paint,
            chrome_radii: self.node_chrome_radii(id),
            custom_render: self
                .nodes
                .has_custom_render()
                .then(|| self.nodes.custom_render(id).cloned())
                .flatten(),
            drop_hover: (self.overlays_a11y.drop_hover.map(|(hover, _)| hover) == Some(id)).then(
                || crate::DropHoverOverlay {
                    fill: model.palette.accent_soft.as_rgba_array(),
                    border: model.palette.accent.as_rgba_array(),
                },
            ),
            document_text_selection,
            document_text_selection_color,
            compositor: self.extracted_compositor(id),
            custom_paint,
        })
    }

    /// The node's painter output for its current size, theme and state,
    /// recorded only when that key moved since the last extraction.
    pub(super) fn custom_paint(
        &self,
        id: StableNodeId,
        painter: &crate::NodePainter,
        layout: LayoutBox,
    ) -> Arc<crate::PaintRecording> {
        let size = [layout.width.max(0.0), layout.height.max(0.0)];
        let state = self.paint_state(id);
        let key = painter.cache_key(size, self.palette_epoch, state);
        let base = self
            .nodes
            .get(id)
            .map(|node| Arc::clone(&node.resolved.0))
            .unwrap_or_default();
        if let Some(held) = self.invalidation.paint_recordings.borrow().get(&id)
            && held.key == key
            && held.measured_text.as_ref().is_none_or(|(style, backend)| {
                *backend == self.text.text_backend
                    && (Arc::ptr_eq(style, &base)
                        || !crate::text_node::classify_computed_style_change(style, &base)
                            .intersects(
                                crate::text_node::TextDirty::SHAPE_STYLE
                                    .union(crate::text_node::TextDirty::CONSTRAINT),
                            ))
            })
        {
            return Arc::clone(&held.recording);
        }
        let engine = self.paint_text_engine.clone();
        let measured = std::cell::Cell::new(false);
        let text_host = WorldPaintTextHost {
            id,
            engine: engine.as_ref(),
            base: &base,
            used: &measured,
        };
        let recording = Arc::new(crate::custom_paint::record(
            painter.painter(),
            self.node_theme(id),
            size,
            state,
            &text_host,
        ));
        let mut recordings = self.invalidation.paint_recordings.borrow_mut();
        // The same ops as last time keep the same `Arc`: the scene reuses
        // its triangles by identity, so a painter that ignores, say, hover is
        // not re-triangulated on it.
        let recording = match recordings.get(&id) {
            Some(held) if *held.recording == *recording => Arc::clone(&held.recording),
            _ => recording,
        };
        let latest = match recordings.get(&id) {
            Some(held) => {
                *held
                    .latest
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::clone(&recording);
                Arc::clone(&held.latest)
            }
            None => Arc::new(std::sync::RwLock::new(Arc::clone(&recording))),
        };
        recordings.insert(
            id,
            super::PaintCacheEntry {
                key,
                recording: Arc::clone(&recording),
                latest,
                measured_text: measured.get().then_some((base, self.text.text_backend)),
            },
        );
        recording
    }

    /// `id`'s card surface painter's output for a card `surface` divided
    /// into `sections`, recorded only when the painter's key, the card's size
    /// or sections, or the theme moved since the last geometry.
    pub(crate) fn modal_surface_paint(
        &self,
        id: StableNodeId,
        painter: &crate::NodePainter,
        surface: LayoutBox,
        sections: crate::ModalSurfaceSections,
    ) -> Arc<crate::PaintRecording> {
        let size = [surface.width.max(0.0), surface.height.max(0.0)];
        let key = painter.surface_cache_key(size, self.palette_epoch, &sections);
        struct ModalSurfacePaintTag;
        let base = self
            .nodes
            .get(id)
            .map(|node| Arc::clone(&node.resolved.0))
            .unwrap_or_default();
        if let Some(held) = self
            .invalidation
            .widget_paint_recordings
            .borrow()
            .get(&id)
            .and_then(|list| {
                list.iter()
                    .find(|(ty, _)| *ty == std::any::TypeId::of::<ModalSurfacePaintTag>())
                    .map(|(_, entry)| entry)
            })
            && held.key == key
            && held.measured_text.as_ref().is_none_or(|(style, backend)| {
                *backend == self.text.text_backend
                    && (Arc::ptr_eq(style, &base)
                        || !crate::text_node::classify_computed_style_change(style, &base)
                            .intersects(
                                crate::text_node::TextDirty::SHAPE_STYLE
                                    .union(crate::text_node::TextDirty::CONSTRAINT),
                            ))
            })
        {
            return Arc::clone(&held.recording);
        }
        let engine = self.paint_text_engine.clone();
        let measured = std::cell::Cell::new(false);
        let text_host = WorldPaintTextHost {
            id,
            engine: engine.as_ref(),
            base: &base,
            used: &measured,
        };
        let recording = Arc::new(crate::custom_paint::record_surface(
            painter.painter(),
            self.node_theme(id),
            size,
            sections,
            &text_host,
        ));
        let mut all_recordings = self.invalidation.widget_paint_recordings.borrow_mut();
        let entries = all_recordings.entry(id).or_default();
        let tag = std::any::TypeId::of::<ModalSurfacePaintTag>();
        // The same ops keep the same `Arc`, so the scene reuses the card's
        // triangles by identity.
        let recording = match entries.iter().find(|(ty, _)| *ty == tag) {
            Some((_, held)) if *held.recording == *recording => Arc::clone(&held.recording),
            _ => recording,
        };
        let entry = super::PaintCacheEntry {
            key,
            recording: Arc::clone(&recording),
            latest: Arc::new(std::sync::RwLock::new(Arc::clone(&recording))),
            measured_text: measured.get().then_some((base, self.text.text_backend)),
        };
        if let Some((_, slot)) = entries.iter_mut().find(|(ty, _)| *ty == tag) {
            *slot = entry;
        } else {
            entries.push((tag, entry));
        }
        recording
    }

    /// `id`'s [`XYPad`](crate::XYPad) backdrop painter output for `plot_bounds`,
    /// recorded only when `paint_key`, `plot_bounds` size, theme, or state changes.
    pub(crate) fn xy_pad_backdrop_paint(
        &self,
        id: StableNodeId,
        painter: &crate::NodePainter,
        plot_bounds: LayoutBox,
    ) -> Arc<crate::PaintRecording> {
        struct XyPadBackdropPaintTag;
        let size = [plot_bounds.width.max(0.0), plot_bounds.height.max(0.0)];
        let state = self.paint_state(id);
        let key = painter.cache_key(size, self.palette_epoch, state);
        let base = self
            .nodes
            .get(id)
            .map(|node| Arc::clone(&node.resolved.0))
            .unwrap_or_default();
        let tag = std::any::TypeId::of::<XyPadBackdropPaintTag>();
        if let Some(held) = self
            .invalidation
            .widget_paint_recordings
            .borrow()
            .get(&id)
            .and_then(|list| {
                list.iter()
                    .find(|(ty, _)| *ty == tag)
                    .map(|(_, entry)| entry)
            })
            && held.key == key
            && held.measured_text.as_ref().is_none_or(|(style, backend)| {
                *backend == self.text.text_backend
                    && (Arc::ptr_eq(style, &base)
                        || !crate::text_node::classify_computed_style_change(style, &base)
                            .intersects(
                                crate::text_node::TextDirty::SHAPE_STYLE
                                    .union(crate::text_node::TextDirty::CONSTRAINT),
                            ))
            })
        {
            return Arc::clone(&held.recording);
        }
        let engine = self.paint_text_engine.clone();
        let measured = std::cell::Cell::new(false);
        let text_host = WorldPaintTextHost {
            id,
            engine: engine.as_ref(),
            base: &base,
            used: &measured,
        };
        let recording = Arc::new(crate::custom_paint::record(
            painter.painter(),
            self.node_theme(id),
            size,
            state,
            &text_host,
        ));
        let mut all_recordings = self.invalidation.widget_paint_recordings.borrow_mut();
        let entries = all_recordings.entry(id).or_default();
        let recording = match entries.iter().find(|(ty, _)| *ty == tag) {
            Some((_, held)) if *held.recording == *recording => Arc::clone(&held.recording),
            _ => recording,
        };
        let entry = super::PaintCacheEntry {
            key,
            recording: Arc::clone(&recording),
            latest: Arc::new(std::sync::RwLock::new(Arc::clone(&recording))),
            measured_text: measured.get().then_some((base, self.text.text_backend)),
        };
        if let Some((_, slot)) = entries.iter_mut().find(|(ty, _)| *ty == tag) {
            *slot = entry;
        } else {
            entries.push((tag, entry));
        }
        recording
    }

    pub(crate) fn clear_xy_pad_backdrop_paint(&self, id: StableNodeId) {
        if !self
            .invalidation
            .widget_paint_recordings
            .borrow()
            .is_empty()
        {
            self.invalidation
                .widget_paint_recordings
                .borrow_mut()
                .remove(&id);
        }
    }

    /// The slot holding `id`'s latest recording, recording it first if it
    /// has none that fits.
    pub(super) fn shared_recording(
        &self,
        id: StableNodeId,
        painter: &crate::NodePainter,
        layout: LayoutBox,
    ) -> Option<super::SharedRecording> {
        self.custom_paint(id, painter, layout);
        self.invalidation
            .paint_recordings
            .borrow()
            .get(&id)
            .map(|held| Arc::clone(&held.latest))
    }

    /// The painter set on `id` apart from its style
    /// ([`crate::UiMutation::SetPainter`]).
    pub fn painter_override(&self, id: StableNodeId) -> Option<&crate::NodePainter> {
        self.invalidation.painter_overrides.get(&id)
    }

    /// The painter a node paints with: one set on the node, else its
    /// style's.
    pub(crate) fn node_painter(&self, id: StableNodeId) -> Option<&crate::NodePainter> {
        if !self.invalidation.painter_overrides.is_empty()
            && let Some(painter) = self.invalidation.painter_overrides.get(&id)
        {
            return Some(painter);
        }
        self.record(id).style.painter.as_ref()
    }

    /// The interaction state a painter sees, from the same facts the
    /// built-in interaction paint reads.
    pub(super) fn paint_state(&self, id: StableNodeId) -> crate::PaintState {
        let record = self.record(id);
        let accessibility = self.nodes.accessibility(id);
        crate::PaintState {
            hovered: self
                .input
                .pointer_hover
                .values()
                .any(|target| *target == id),
            pressed: self
                .input
                .pointer_press
                .values()
                .any(|target| *target == id),
            focused: self.focus_visible(record.document) == Some(id),
            disabled: accessibility.disabled,
            selected: accessibility.checked == Some(true)
                || accessibility.mixed
                || accessibility.selected == Some(true),
        }
    }
}

/// What `PaintContext::measure_text` and `PaintContext::text_path` use: the
/// host's `nana-text` engine when one has shaped this world, falling back to
/// the em estimate (and empty outline) otherwise.
struct WorldPaintTextHost<'a> {
    id: StableNodeId,
    engine: Option<&'a nana_text::SharedTextEngine>,
    base: &'a crate::ComputedStyle,
    used: &'a std::cell::Cell<bool>,
}

impl crate::custom_paint::PaintTextHost for WorldPaintTextHost<'_> {
    fn measure_text(
        &self,
        text: &crate::PaintText,
        size: f32,
        max_width: Option<f32>,
    ) -> crate::PaintTextMetrics {
        self.used.set(true);
        match self.engine {
            Some(engine) => crate::custom_paint::paint_text_metrics_from_engine(
                engine, self.base, text, size, max_width,
            ),
            None => {
                let _ = self.id;
                let (style, constraints, content) =
                    crate::custom_paint::paint_text_request(self.base, text, size, max_width);
                let metrics = crate::components::measure_em_text(&content, &style, constraints);
                crate::custom_paint::paint_text_metrics_fallback(&metrics, size)
            }
        }
    }

    fn text_path(
        &self,
        text: &crate::PaintText,
        size: f32,
        origin: [f32; 2],
        max_width: Option<f32>,
    ) -> crate::PaintPath {
        self.used.set(true);
        match self.engine {
            Some(engine) => crate::custom_paint::paint_text_to_path(
                engine, self.base, text, size, origin, max_width,
            ),
            None => crate::PaintPath::new(),
        }
    }
}

impl UiWorld {
    pub(super) fn extracted_text_spans(&self, id: StableNodeId) -> Vec<ExtractedTextSpan> {
        let model = self.node_style_model(id);
        // A preedit shifts every offset after it; an empty one shifts none.
        if self
            .nodes
            .editor(id)
            .is_some_and(|editor| editor.session.is_composing())
        {
            return Vec::new();
        }
        if self
            .nodes
            .text_input_presentation(id)
            .is_some_and(|presentation| presentation.placeholder)
        {
            return Vec::new();
        }
        if self.text_input_is_secure(id) {
            return Vec::new();
        }
        // 括号配对着色：与语法高亮同一字形管线（ExtractedTextSpan →
        // 场景文本 span）。括号字符的覆盖色优先于语法 span（合并时切分
        // 重叠的语法 span），语义上括号配对色取代该字符的 punctuation 色。
        // 折叠态：值空间语法 span 先经显示视图重投到显示串（起点落在
        // 隐藏区间内部的钳到摘要之后；跨折叠区间的在边界切分；摘要文本
        // 保持中性色），与显示空间的括号 span 同空间合并。无 span 时零
        // 分配跳过视图构建。
        // 与 shape 路径同门（`text_input_presentation_source` 仅多行态构
        // 视图）：单行输入不构折叠/inlay 显示视图，两条路径对单行喂入
        // 的 inlay 一致不呈现。
        let display_view = if self.nodes.contains(id)
            && self.nodes.accessibility(id).multiline
            && (self.nodes.text_inlays(id).is_some()
                || self
                    .nodes
                    .text_presentation(id)
                    .is_some_and(|presentation| !presentation.spans.is_empty()))
        {
            self.text_display_view(id)
        } else {
            None
        };
        let syntax_spans = self
            .nodes
            .text_presentation(id)
            .map(|presentation| {
                if presentation.spans.is_empty() {
                    return Vec::new();
                }
                presentation
                    .spans
                    .iter()
                    .flat_map(|span| {
                        let pieces = match display_view.as_ref() {
                            Some(view) => crate::world::text::remap_span_to_display(
                                (span.start, span.end),
                                view,
                            ),
                            None => vec![(span.start, span.end)],
                        };
                        pieces
                            .into_iter()
                            .map(move |(start, end)| ExtractedTextSpan {
                                start,
                                end,
                                color: model.color(span.color).as_rgba_array().into(),
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let bracket_spans = self
            .nodes
            .text_input_presentation(id)
            .map(|presentation| {
                presentation
                    .bracket_color_spans
                    .iter()
                    .filter(|&&(_, end, _)| end <= presentation.display_value.len())
                    .copied()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        // merge_bracket_glyph_spans 对空括号表原样返回语法 span，无需单独
        // 短路。
        let palette = &model.palette;
        let merged = merge_bracket_glyph_spans(syntax_spans, &bracket_spans, |depth| {
            bracket_depth_color(palette, depth)
        });
        // 行内 inlay 着色：插入区间整段 Muted 灰字（同字号，单 Attrs 限制
        // 下的声明式取舍），inlay 区间优先——与 inlay 重叠的基础层被切分
        // 丢弃。无 inlay 时零分配原样返回；组合期显示视图已不含 inlay。
        let inlay_spans: Vec<(usize, usize)> = display_view
            .as_ref()
            .map(|view| {
                view.spans
                    .iter()
                    .filter(|span| matches!(span.kind, TextDisplaySpanKind::Inlay))
                    .map(|span| (span.display_start, span.display_start + span.display_len))
                    .collect()
            })
            .unwrap_or_default();
        merge_inlay_glyph_spans(
            merged,
            &inlay_spans,
            model.color(SemanticColorRole::Muted).as_rgba_array(),
        )
    }

    /// Display-space byte spans of active non-empty selections in a
    /// `TextInput` / `TextArea`, for applying `::selection { color: ... }`.
    fn editor_selection_display_spans(&self, id: StableNodeId) -> Vec<(usize, usize)> {
        if self
            .nodes
            .editor(id)
            .is_some_and(|editor| editor.session.is_composing())
        {
            return Vec::new();
        }
        if self
            .nodes
            .text_input_presentation(id)
            .is_some_and(|presentation| presentation.placeholder)
        {
            return Vec::new();
        }
        let Some(state) = self.nodes.text_input(id) else {
            return Vec::new();
        };
        let secure = self.text_input_is_secure(id);
        let display_view =
            if !secure && self.nodes.contains(id) && self.nodes.accessibility(id).multiline {
                self.text_display_view(id)
            } else {
                None
            };
        let display_len = self
            .nodes
            .text_input_presentation(id)
            .filter(|p| !p.display_value.is_empty() || state.value.is_empty())
            .map(|p| p.display_value.len())
            .unwrap_or_else(|| {
                if secure {
                    crate::text_editing::masked_offset(state.value, state.value.len())
                } else if let Some(view) = display_view.as_ref() {
                    view.value.len()
                } else {
                    state.value.len()
                }
            });
        let map_offset = |offset: usize| -> usize {
            let mapped = if secure {
                crate::text_editing::masked_offset(state.value, offset)
            } else if let Some(view) = display_view.as_ref() {
                view.display_of(offset)
            } else {
                offset
            };
            mapped.min(display_len)
        };
        let mut ranges = Vec::new();
        if state.selection.is_valid_for(state.value) && !state.selection.is_collapsed() {
            let ordered = state.selection.ordered();
            let start = map_offset(ordered.start);
            let end = map_offset(ordered.end);
            if start < end {
                ranges.push((start, end));
            }
        }
        for sel in state.additional_selections {
            if sel.is_valid_for(state.value) && !sel.is_collapsed() {
                let ordered = sel.ordered();
                let start = map_offset(ordered.start);
                let end = map_offset(ordered.end);
                if start < end {
                    ranges.push((start, end));
                }
            }
        }
        ranges.compact_sort_by_key(|&(start, end)| (start, end));
        ranges
    }
}

impl UiWorld {
    /// Extract only dirty nodes. Hidden nodes stay present with `visible=false`
    /// so an incremental renderer can remove their previous primitives.
    pub fn extract_nodes(&self, ids: &[StableNodeId]) -> Vec<ExtractedNode> {
        let mut memo = AncestorMemo::default();
        let mut extracted = Vec::with_capacity(ids.len());
        extracted.extend(
            ids.iter()
                .filter_map(|&id| self.extract_node_memo(id, &mut memo)),
        );
        extracted
    }

    /// [`Self::extract_nodes`] for a renderer that keeps what it extracted.
    pub fn extract_nodes_reusing<'a>(
        &self,
        ids: &[StableNodeId],
        previous: impl Fn(StableNodeId) -> Option<crate::SceneReuseInfo<'a>>,
    ) -> (Vec<ExtractedNode>, Vec<ExtractedMove>) {
        self.extract_nodes_reusing_skipping(ids, &[], previous)
    }

    /// [`Self::extract_nodes_reusing`] while a scene-owned movement run
    /// already accounts for `skip` nodes. Their records stay in place and
    /// their positions are represented by the run's bounded translation.
    #[doc(hidden)]
    pub fn extract_nodes_reusing_skipping<'a>(
        &self,
        ids: &[StableNodeId],
        skip: &[StableNodeId],
        previous: impl Fn(StableNodeId) -> Option<crate::SceneReuseInfo<'a>>,
    ) -> (Vec<ExtractedNode>, Vec<ExtractedMove>) {
        let epoch = self.invalidation.render_epoch.get();
        let _origins = self.remember_page_origins();
        let mut memo = AncestorMemo::default();
        let mut extracted = Vec::with_capacity(ids.len());
        let mut moved = Vec::new();
        for &id in ids {
            if skip.binary_search(&id).is_ok() {
                continue;
            }
            if self.only_moved_since(id, epoch)
                && let Some(held) = previous(id)
                && (!self.nodes.has_widget_visuals()
                    || !self
                        .nodes
                        .widget_visual(id)
                        .is_some_and(|w| w.is(crate::VisualRole::READS_PAGE)))
                && self.keeps_select_menu(id, held.overlay)
            {
                moved.extend(self.extract_move_memo(id, held.audit_record, &mut memo));
            } else if self.only_room_asked_since(id, epoch)
                && let Some(held) = previous(id)
                && self.keeps_select_menu(id, held.overlay)
            {
                // Kept unchanged.
            } else {
                extracted.extend(self.extract_node_memo(id, &mut memo));
            }
        }
        #[cfg(any(test, feature = "layout-verify"))]
        self.check_records_kept_under_moves(ids, &|id| previous(id).and_then(|i| i.audit_record));
        #[cfg(any(test, feature = "layout-verify"))]
        self.check_records_kept_unmarked(
            &extracted
                .iter()
                .map(|record| record.id)
                .chain(moved.iter().map(|moved| moved.id))
                .chain(skip.iter().copied())
                .collect(),
            &|id| previous(id).and_then(|i| i.audit_record),
        );
        let next_epoch = epoch.wrapping_add(1);
        self.invalidation
            .render_epoch
            .set(if next_epoch == u32::MAX {
                0
            } else {
                next_epoch
            });
        (extracted, moved)
    }

    /// The cold check of what a move keeps: under every node of `ids` whose
    /// box moved since the record the renderer holds, each record the
    /// renderer keeps -- a node this call does not extract -- is what a cold
    /// extraction gives, but for the page box it was extracted at (which a
    /// record in its own coordinates only carries for reference). A node
    /// below a move whose geometry reads the page and was not extracted
    /// again holds where it stood, and fails here.
    ///
    /// Linear in the moved subtrees, so it runs on worlds the size tests
    /// build ([`KEPT_RECORD_AUDIT_LIMIT`]).
    #[cfg(any(test, feature = "layout-verify"))]
    fn check_records_kept_under_moves<'a>(
        &self,
        ids: &[StableNodeId],
        previous: &impl Fn(StableNodeId) -> Option<&'a ExtractedNode>,
    ) {
        if self.nodes.len() > KEPT_RECORD_AUDIT_LIMIT {
            return;
        }
        let batch: NodeSet = ids.iter().copied().collect();
        let mut seen = NodeSet::default();
        for &root in ids {
            let Some(held) = previous(root) else {
                continue;
            };
            if held.local_layout == self.nodes.local_layout(root)
                && held.layout_frame == self.nodes.layout_frame(root)
            {
                continue;
            }
            for id in self.subtree_ids(root) {
                if id == root || batch.contains(&id) || !seen.insert(id) {
                    continue;
                }
                let Some(held) = previous(id) else {
                    continue;
                };
                let Some(mut cold) = self.extract_node_memo(id, &mut AncestorMemo::default())
                else {
                    continue;
                };
                cold.layout.x = held.layout.x;
                cold.layout.y = held.layout.y;
                let mut differs = extracted_fields_differ(held, &cold);
                // A row kept under a move while it presents keeps the compositor
                // bindings it was extracted with (`KEPT_RECORD_UNCHECKED`).
                differs.retain(|field| *field != "compositor");
                assert!(
                    differs.is_empty(),
                    "{id:?}: kept under {root:?}, which moved, its record differs from a \
                     cold extraction in {differs:?}"
                );
            }
        }
    }

    /// The cold check of what no mark keeps: every record the renderer
    /// holds for a node this call does not hand back (`handed`: in full or
    /// as a move) -- one not asked for, one asked for that the call found
    /// nothing to say of, or one kept below a move -- is what a cold
    /// extraction gives, but for the
    /// page box it was extracted at and the fields of
    /// [`KEPT_RECORD_UNCHECKED`]. A write that changes a node's record
    /// without marking it for render fails here, whichever test makes it.
    ///
    /// A node that no longer extracts is the renderer's to drop from the
    /// removals of the frame, and is not looked at. Linear in the world, so
    /// it runs on worlds the size tests build ([`KEPT_RECORD_AUDIT_LIMIT`]).
    #[cfg(any(test, feature = "layout-verify"))]
    fn check_records_kept_unmarked<'a>(
        &self,
        handed: &NodeSet,
        previous: &impl Fn(StableNodeId) -> Option<&'a ExtractedNode>,
    ) {
        if self.nodes.len() > KEPT_RECORD_AUDIT_LIMIT {
            return;
        }
        for id in self.nodes.keys() {
            if handed.contains(&id) {
                continue;
            }
            let Some(held) = previous(id) else {
                continue;
            };
            let Some(mut cold) = self.extract_node_memo(id, &mut AncestorMemo::default()) else {
                continue;
            };
            cold.layout.x = held.layout.x;
            cold.layout.y = held.layout.y;
            let mut differs = extracted_fields_differ(held, &cold);
            differs.retain(|field| !KEPT_RECORD_UNCHECKED.contains(field));
            assert!(
                differs.is_empty(),
                "{id:?}: not marked for render, its record differs from a cold extraction in \
                 {differs:?}"
            );
        }
    }

    /// Whether the only mark on `id` since `epoch` began is a move above it
    /// asking whether its open menu still lands where its record has it
    /// (`settle_layout_moves`).
    fn only_room_asked_since(&self, id: StableNodeId, epoch: u32) -> bool {
        self.nodes.get(id).is_some_and(|node| {
            self.nodes.render_room_epoch(id) == epoch
                && node.render_full_epoch != epoch
                && node.render_moved_epoch != epoch
        })
    }

    /// Whether `held`, the record the renderer keeps of `id`, still has the
    /// menu an open select field would be given now. Everything an open menu
    /// reads of where its field stands goes through where its surface lands
    /// in the field's coordinates ([`Self::local_select_menu_surface`]); the
    /// rest of the record is the field's own. An editor's popups are asked
    /// the same of their panels. Any other record keeps.
    ///
    /// Where the kept record has them is what the record's paint says
    /// ([`crate::WidgetPaintOutput::attached_popup_surface`],
    /// [`crate::WidgetPaintOutput::editor_popup_panels`]): which slot a
    /// component paints a surface in is the component's.
    fn keeps_select_menu(
        &self,
        id: StableNodeId,
        overlay: Option<crate::SceneReuseOverlay>,
    ) -> bool {
        let Some(overlay) = overlay else {
            return true;
        };
        self.widget_visual_ref(id)
            .is_some_and(|visual| visual.keeps_floating_overlay(id, self, Some(overlay)))
    }

    fn only_moved_since(&self, id: StableNodeId, epoch: u32) -> bool {
        self.nodes
            .get(id)
            .is_some_and(|node| node.render_moved_epoch == epoch && node.render_full_epoch != epoch)
    }

    /// Where the node's box and result now stand. Whether the node is
    /// extracted at all is asked again: that is not the node's own.
    fn extract_move_memo(
        &self,
        id: StableNodeId,
        #[cfg_attr(not(any(test, feature = "layout-verify")), allow(unused_variables))]
        audit_record: Option<&ExtractedNode>,
        memo: &mut AncestorMemo,
    ) -> Option<ExtractedMove> {
        if !self.presence_live_memo(id, memo) {
            return None;
        }
        let record = self.nodes.get(id)?;
        let moved = ExtractedMove {
            id,
            layout: self.record_layout_box(id, record),
            local_layout: self.nodes.local_layout(id),
            layout_frame: self.nodes.layout_frame(id),
            extracted_layout: self.extracted_layout(id),
        };
        #[cfg(any(test, feature = "layout-verify"))]
        if let Some(held) = audit_record {
            let mut reused = held.clone();
            reused.local_layout = moved.local_layout;
            reused.layout_frame = moved.layout_frame;
            reused.extracted_layout = moved.extracted_layout;
            let mut full = self
                .extract_node_memo(id, &mut AncestorMemo::default())
                .expect("a live node extracts");
            full.layout.x = held.layout.x;
            full.layout.y = held.layout.y;
            let differs = extracted_fields_differ(&reused, &full);
            assert!(
                differs.is_empty(),
                "{id:?}: a moved node's reused record differs from a full \
                 extraction in {differs:?}"
            );
        }
        Some(moved)
    }
}

/// The largest world [`UiWorld::check_records_kept_under_moves`] checks.
#[cfg(any(test, feature = "layout-verify"))]
const KEPT_RECORD_AUDIT_LIMIT: usize = 1024;

/// The fields [`UiWorld::check_records_kept_unmarked`] leaves out: each is
/// known to go stale on a node nothing marks, and none is the node's own
/// style.
///
/// - `style`: what the node inherits. An ancestor's opacity is not carried
///   to the records below it by design (`UiWorld::restyle`), and a language
///   named above a box that holds no text is not either.
/// - `extracted_layout`: a box that loses its layout result keeps the one
///   its record has.
/// - `compositor`: a row kept under a move while it presents keeps the
///   bindings it was extracted with.
#[cfg(any(test, feature = "layout-verify"))]
const KEPT_RECORD_UNCHECKED: [&str; 3] = ["style", "extracted_layout", "compositor"];

/// Whether two records carry the same style as far as a renderer reads it:
/// equal, or apart only by fields no write marks the node for render for
/// (`UiWorld::restyle`), which the record keeps as it was extracted:
///
/// - a spelling layout and paint read alike (an axis left unset for a
///   column): a write equal in effect marks nothing;
/// - a field only layout resolves that no renderer reads off the record
///   ([`record_style_read_differs`](super::record_style_read_differs)) --
///   sizes and their limits, gaps, alignment, flow, grid, writing, and
///   the insets and margins of a box that is not sticky;
/// - the cursor, which the host reads off the resolved style, and
///   inertness, which hit testing, focus and accessibility read.
///
/// Every other field compares, and so does everything a renderer reads
/// ([`record_style_read`]): the position, the overflow, an inline display,
/// the padding, and a sticky box's insets and margins. A renderer that comes to read one of the fields let
/// through here adds it to `record_style_read_differs`.
#[cfg(any(test, feature = "layout-verify"))]
type RecordStyleRead = (
    nana_ui_core::PositionSpec,
    [nana_ui_core::OverflowSpec; 2],
    bool,
    [Option<nana_ui_core::LengthSpec>; 5],
    Option<(
        [Option<nana_ui_core::LengthSpec>; 9],
        nana_ui_core::LogicalBoxEdges,
    )>,
);

/// The layout fields a renderer reads off a record's style, written out a
/// second time rather than asked of
/// [`record_style_read_differs`](super::record_style_read_differs), so that
/// a field dropped there is a record this check finds stale. The two say
/// the same thing and change together.
#[cfg(any(test, feature = "layout-verify"))]
fn record_style_read(layout: &LayoutStyle) -> RecordStyleRead {
    (
        layout.position,
        [layout.overflow_x, layout.overflow_y],
        layout.display == Some(nana_ui_core::DisplaySpec::Inline),
        [
            layout.padding,
            layout.padding_top,
            layout.padding_right,
            layout.padding_bottom,
            layout.padding_left,
        ],
        (layout.position == nana_ui_core::PositionSpec::Sticky).then(|| {
            (
                [
                    layout.offset_top,
                    layout.offset_right,
                    layout.offset_bottom,
                    layout.offset_left,
                    layout.margin,
                    layout.margin_top,
                    layout.margin_right,
                    layout.margin_bottom,
                    layout.margin_left,
                ],
                nana_ui_core::LogicalBoxEdges::clone(&layout.logical_edges),
            )
        }),
    )
}

#[cfg(any(test, feature = "layout-verify"))]
fn same_source_style(a: &crate::ExtractedStyle, b: &crate::ExtractedStyle) -> bool {
    if a == b {
        return true;
    }
    let mut layout = LayoutStyle::clone(&a.layout);
    layout.cursor.clone_from(&b.layout.cursor);
    layout.inert = b.layout.inert;
    record_style_read(&layout) == record_style_read(&b.layout)
        && layout
            .changed_fields(&b.layout)
            .difference(LayoutStyleChange::GEOMETRY)
            .is_empty()
        && a.text_horizontal_alignment == b.text_horizontal_alignment
        && a.text_vertical_alignment == b.text_vertical_alignment
        && a.escapes_parent_clip == b.escapes_parent_clip
}

/// The fields of two records that are not equal, by name. Layout boxes
/// compare to the bit, and the style by what it says
/// ([`same_source_style`]).
#[cfg(any(test, feature = "layout-verify"))]
fn extracted_fields_differ(a: &ExtractedNode, b: &ExtractedNode) -> Vec<&'static str> {
    let ExtractedNode {
        extracted_layout,
        id,
        kind,
        parent,
        visual_parent,
        overlay_visual_parent,
        children,
        layout,
        local_layout,
        layout_frame,
        scroll_offset,
        source_style,
        style,
        text,
        text_metrics,
        text_layout,
        text_preserve_lines,
        z_index,
        focused,
        editable,
        text_spans,
        rich_text,
        rich_editor,
        glyph_presentation,
        widget_paint,
        chrome_radii,
        custom_render,
        drop_hover,
        document_text_selection,
        document_text_selection_color,
        compositor,
        custom_paint,
    } = a;
    let bits =
        |layout: &LayoutBox| [layout.x, layout.y, layout.width, layout.height].map(f32::to_bits);
    let mut differ = Vec::new();
    let mut check = |name: &'static str, equal: bool| {
        if !equal {
            differ.push(name);
        }
    };
    check("extracted_layout", *extracted_layout == b.extracted_layout);
    check("id", *id == b.id);
    check("kind", *kind == b.kind);
    check("parent", *parent == b.parent);
    check("visual_parent", *visual_parent == b.visual_parent);
    check(
        "overlay_visual_parent",
        *overlay_visual_parent == b.overlay_visual_parent,
    );
    check("children", *children == b.children);
    check("layout", bits(layout) == bits(&b.layout));
    check("local_layout", bits(local_layout) == bits(&b.local_layout));
    check("layout_frame", *layout_frame == b.layout_frame);
    check("scroll_offset", *scroll_offset == b.scroll_offset);
    check(
        "source_style",
        same_source_style(source_style, &b.source_style),
    );
    check("style", *style == b.style);
    check("text", *text == b.text);
    check("text_metrics", *text_metrics == b.text_metrics);
    check("text_layout", *text_layout == b.text_layout);
    check(
        "text_preserve_lines",
        *text_preserve_lines == b.text_preserve_lines,
    );
    check("z_index", *z_index == b.z_index);
    check("focused", *focused == b.focused);
    check("editable", *editable == b.editable);
    check("text_spans", *text_spans == b.text_spans);
    check("rich_text", *rich_text == b.rich_text);
    check("rich_editor", *rich_editor == b.rich_editor);
    check(
        "glyph_presentation",
        *glyph_presentation == b.glyph_presentation,
    );
    check("widget_paint", *widget_paint == b.widget_paint);
    check("chrome_radii", *chrome_radii == b.chrome_radii);
    check("custom_render", *custom_render == b.custom_render);
    check("drop_hover", *drop_hover == b.drop_hover);
    check(
        "document_text_selection",
        *document_text_selection == b.document_text_selection,
    );
    check(
        "document_text_selection_color",
        *document_text_selection_color == b.document_text_selection_color,
    );
    check("compositor", *compositor == b.compositor);
    check("custom_paint", *custom_paint == b.custom_paint);
    differ
}

impl UiWorld {
    /// Produce a renderer-neutral snapshot in retained document order.
    pub fn extract_document(&self, document: DocumentId) -> Vec<ExtractedNode> {
        let mut memo = AncestorMemo::default();
        self.document_order(document)
            .into_iter()
            .filter_map(|id| {
                self.extract_node_memo(id, &mut memo)
                    .filter(|node| node.style.visible)
            })
            .collect()
    }
}

/// The same box to the bit: a menu's surface kept only when where it lands
/// is exactly what a cold extraction gives.
pub fn same_box(a: LayoutBox, b: LayoutBox) -> bool {
    a.x.to_bits() == b.x.to_bits()
        && a.y.to_bits() == b.y.to_bits()
        && a.width.to_bits() == b.width.to_bits()
        && a.height.to_bits() == b.height.to_bits()
}
