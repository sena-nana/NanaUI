//! Scene primitives projection.

use super::*;

impl UiScene {
    fn resolve_overlay_mount_z(&self, node: &SceneNodeMeta, base_z: i32) -> i32 {
        match crate::scene::effective_overlay_visual_parent(&self.nodes, node) {
            nana_ui_scene_ir::VisualParent::TopLayer => {
                base_z.max(nana_ui_scene_ir::TOP_LAYER_Z_INDEX)
            }
            nana_ui_scene_ir::VisualParent::Modal(modal_id) => self
                .nodes
                .get(&modal_id)
                .map_or(0, |modal| modal.z_index)
                .saturating_add(base_z),
            _ => base_z,
        }
    }

    /// Where the node being built stands: its transform on the page, its
    /// box there, and what its ancestors hand it.
    fn stands_at(&mut self, node: &SceneNodeMeta) -> (AffineTransform, LayoutBox, AncestorState) {
        let inherited = self.ancestor_state_mut(node);
        let page_layout = self.rebuild_layout(node);
        let local = self.rebuild_logical_transform(
            node,
            page_layout,
            inherited.3.blocks_3d,
            inherited.3.parent_perspective,
        );
        (inherited.0.then(local), page_layout, inherited)
    }

    /// The boxes that turned to face the other way since what they hold was
    /// built. What is in one is held aside while it faces away, and is built
    /// again with it.
    pub(super) fn take_turned(&mut self) -> Vec<StableNodeId> {
        let ids: Vec<StableNodeId> = self.turned_away.keys().copied().collect();
        ids.into_iter()
            .filter(|id| {
                let node = self
                    .nodes
                    .get(id)
                    .cloned()
                    .expect("dropped with its record");
                let (transform, page_layout, _) = self.stands_at(&node);
                let away = faces_away(&node, transform, page_layout);
                self.turned_away.insert(*id, away) != Some(away)
            })
            .collect()
    }

    /// The presenting texts whose transition masks span another part of
    /// them than they were built with, for a clip or a transform above them.
    pub(super) fn texts_shown_otherwise(&mut self) -> Vec<StableNodeId> {
        let ids: Vec<StableNodeId> = self.glyph_live.keys().copied().collect();
        ids.into_iter()
            .filter(|&id| {
                let held = self.node_primitives(id).find_map(|(_, held)| {
                    let own = held.reproject.extra.as_ref()?.own_viewport?;
                    let ScenePrimitiveKind::Text { presentation, .. } = &held.primitive.kind else {
                        return None;
                    };
                    let viewport = presentation.as_ref()?.transitions.viewport;
                    Some((held.primitive.bounds, own, viewport))
                });
                let (Some((bounds, own, viewport)), Some(node)) =
                    (held, self.nodes.get(&id).cloned())
                else {
                    return false;
                };
                let (transform, _, (_, _, clips, _)) = self.stands_at(&node);
                let origin = self.rebuild_paint_origin(&node);
                viewport != Some(shown_of_text(bounds, own, transform, origin, &clips))
            })
            .collect()
    }

    #[cfg(debug_assertions)]
    pub(super) fn rebuild_node_primitives(
        &mut self,
        id: StableNodeId,
        changes: &mut DeltaChanges,
    ) -> usize {
        self.rebuild_node_primitives_with_extracted(id, None, changes)
    }

    /// Rebuild one node's primitives, either materializing from `extracted` or
    /// re-projecting retained primitives from `SceneNodeMeta` when un-extracted.
    pub(super) fn rebuild_node_primitives_with_extracted(
        &mut self,
        id: StableNodeId,
        extracted: Option<&ExtractedNode>,
        changes: &mut DeltaChanges,
    ) -> usize {
        self.build = next_primitive_revision();
        let build = self.build;
        self.current_build_parent_clips = None;
        match extracted {
            Some(extracted) => self.build_node_primitives_from_extracted(id, extracted, changes),
            None => self.reproject_node_primitives(id, changes),
        }
        self.current_build_parent_clips = None;
        if extracted.is_some() {
            self.retire_node_primitives(id, |held| held.build != build, changes);
        }
        let count = self.node_primitives(id).count();
        if let Some(meta) = self.nodes.get_mut(&id) {
            let slot_count = u16::try_from(count).unwrap_or(u16::MAX);
            if meta.slot_count != slot_count {
                Arc::make_mut(meta).slot_count = slot_count;
            }
        }
        count
    }

    fn build_node_primitives_from_extracted(
        &mut self,
        id: StableNodeId,
        extracted: &ExtractedNode,
        changes: &mut DeltaChanges,
    ) {
        self.origin_bound.remove(&id);
        self.offset_bound.remove(&id);
        self.glyph_live.remove(&id);
        self.gpu_payload_live.remove(&id);
        self.glyph_objects.remove(&id);
        self.suppressed_primitives.remove(&id);
        let Some(node) = self.nodes.get(&id).cloned() else {
            if !self.widget_vector_paint.is_empty() {
                self.widget_vector_paint.remove(&id);
            }
            return;
        };
        let local_opacity = local_opacity(&node);
        if !node.style_visible() || local_opacity <= 0.0 {
            if extracted.custom_paint.is_none() && !self.custom_paint.is_empty() {
                self.custom_paint.remove(&id);
            }
            if !self.widget_vector_paint.is_empty() {
                self.widget_vector_paint.remove(&id);
            }
            return;
        }
        let inside_glyph = self.inside_ancestor_glyph_mut(&node);
        let (transform, page_layout, (_, parent_opacity, parent_clips, parent_3d)) =
            self.stands_at(&node);
        let bounds = scene_rect(Self::record_box(&node));
        let self_backface_hidden =
            parent_3d.backface_hidden || faces_away(&node, transform, page_layout);
        self.current_build_parent_clips = Some((id, parent_clips.len()));
        let opacity = if is_opacity_group(&self.nodes, &node) {
            parent_opacity
        } else {
            parent_opacity * local_opacity
        };
        let style = extracted.source_style.layout.as_ref();
        let overflow = overflow_clip_region(style, bounds, AffineTransform::IDENTITY);
        let clip_path = clip_path_region(style, bounds, AffineTransform::IDENTITY);
        let clips: Arc<[ClipRegion]> = {
            let mut chain = parent_clips.to_vec();
            chain.extend(overflow.clone());
            chain.extend(clip_path.clone());
            chain.into()
        };
        let surface_clips: Arc<[ClipRegion]> = match &clip_path {
            Some(region) => {
                let mut chain = parent_clips.to_vec();
                chain.push(region.clone());
                chain.into()
            }
            None => Arc::clone(&parent_clips),
        };
        let node_order = self.node_order.get(&id).copied().unwrap_or_default();
        let visible = !inside_glyph && opacity > 0.0 && !self_backface_hidden;
        if !visible {
            self.suppressed_build_target = Some(id);
        }
        let custom_paint = match extracted.custom_paint.as_ref() {
            Some(recording) => {
                let node_mask = super::custom_paint::node_mask(extracted).map(Arc::new);
                Some(self.prepare_custom_paint(id, recording, node_mask))
            }
            None => {
                if !self.custom_paint.is_empty() {
                    self.custom_paint.remove(&id);
                }
                None
            }
        };
        if extracted
            .custom_paint
            .as_deref()
            .is_none_or(|recording| recording.default_phase().is_some())
        {
            let surface_border_color = extracted.style.border_color;
            let color = style.resolved_border_color().or(surface_border_color);
            let edges = style.paint_border_edges_with(color);
            let (surface_background, surface_border_color, surface_border_width) = (
                extracted.style.background,
                color,
                edges.top.max(edges.right).max(edges.bottom).max(edges.left),
            );
            let widget_root = extracted
                .widget_paint
                .as_deref()
                .and_then(|w| w.root_surface.as_ref());
            let background_slot = match widget_root.and_then(|rs| rs.background) {
                Some(background) => background,
                None => style
                    .paint_colors
                    .background
                    .or(surface_background.map(nana_ui_core::PaintColor::srgb)),
            };
            let border_slot = match widget_root.and_then(|rs| rs.border_color) {
                Some(border) => border,
                None => style
                    .paint_colors
                    .border
                    .or(surface_border_color.map(nana_ui_core::PaintColor::srgb)),
            };
            let surface_background = match widget_root.and_then(|rs| rs.background) {
                Some(background) => background.map(nana_ui_core::PaintColor::to_srgb),
                None => surface_background,
            };
            let surface_border_color = match widget_root.and_then(|rs| rs.border_color) {
                Some(border) => border.map(nana_ui_core::PaintColor::to_srgb),
                None => surface_border_color,
            };
            let surface_border_width = widget_root
                .and_then(|rs| rs.border_width)
                .unwrap_or(surface_border_width);
            let root_paint = extracted
                .widget_paint
                .as_deref()
                .map_or(RootSurfacePaint::Style, |w| w.root_paint);
            if root_paint != RootSurfacePaint::None
                && (style.has_surface_paint()
                    || style.paints_any_border()
                    || (root_paint == RootSurfacePaint::Style
                        && (extracted.style.background.is_some()
                            || surface_background.is_some()
                            || extracted.style.border_color.is_some()
                            || surface_border_color.is_some()
                            || style.paints_any_border())))
            {
                self.insert_primitive_with_reproject(
                    ScenePrimitive {
                        id: PrimitiveId { node: id, slot: 0 },
                        node: id,
                        bounds,
                        transform: AffineTransform::IDENTITY,
                        clips: Arc::clone(&surface_clips),
                        opacity,
                        z_index: node.z_index,
                        document_order: node_order,
                        outside_own_layer: false,
                        kind: ScenePrimitiveKind::Quad {
                            background: background_slot,
                            border_color: border_slot,
                            border_width: surface_border_width,
                            corner_radius: surface_corner_radii(style, bounds.width, bounds.height),
                            shadow: style
                                .paint
                                .primary_box_shadow()
                                .map(ComponentElevation::from_box_shadow)
                                .or_else(|| {
                                    style.paint.elevation.map(|role| {
                                        ComponentElevation::from_shadow(self.effects.shadow(role))
                                    })
                                })
                                .or_else(|| widget_root.and_then(|rs| rs.fallback_elevation)),
                            surface: {
                                let mut surface = quad_surface_from_style(
                                    style,
                                    extracted.style.ring_color,
                                    bounds.width,
                                    bounds.height,
                                );
                                if is_filter_group(&self.nodes, &node)
                                    || presents_filter(&self.nodes, &node)
                                {
                                    surface.filter = None;
                                }
                                let component_owns_border = widget_root.is_some_and(|rs| {
                                    rs.border_color.is_some() || rs.border_width.is_some()
                                });
                                if !component_owns_border {
                                    let edges = style.paint_border_edges_with(surface_border_color);
                                    surface.border_widths =
                                        [edges.top, edges.right, edges.bottom, edges.left];
                                    let resolved = style.paint_border_edge_colors();
                                    for (side, resolved) in
                                        surface.border_colors.iter_mut().zip(resolved)
                                    {
                                        *side = side.or((resolved[3] > 0.0)
                                            .then(|| nana_ui_core::PaintColor::srgb(resolved)));
                                    }
                                    surface.border_styles = style.paint_border_style_codes();
                                }
                                Box::new(surface)
                            },
                        },
                    },
                    PrimitiveReproject {
                        is_surface_quad: true,
                        ..PrimitiveReproject::default()
                    },
                    changes,
                );
            }
            let viewer_owns_content = node.flags.contains(NodeMetaFlags::PAINTS_CUSTOM_RENDER);
            if let Some(custom) = extracted.custom_render.clone()
                && !viewer_owns_content
            {
                if let Some(until) = custom.transition_until()
                    && until > std::time::Duration::ZERO
                {
                    self.gpu_payload_live.insert(id, until);
                }
                let kind = ScenePrimitiveKind::from_gpu_node(
                    custom,
                    style.paint.mask.clone(),
                    surface_corner_radii(style, bounds.width, bounds.height),
                );
                let clips = if matches!(kind, ScenePrimitiveKind::HostTexture { .. }) {
                    &surface_clips
                } else {
                    &clips
                };
                self.insert_primitive(
                    ScenePrimitive {
                        id: PrimitiveId { node: id, slot: 1 },
                        node: id,
                        bounds,
                        transform: AffineTransform::IDENTITY,
                        clips: Arc::clone(clips),
                        opacity,
                        z_index: node.z_index,
                        document_order: node_order,
                        outside_own_layer: false,
                        kind,
                    },
                    changes,
                );
            }
            let text_env = NodeTextEnv {
                bounds,
                transform,
                parent_clips: &parent_clips,
                overflow: &overflow,
                clip_path: &clip_path,
            };
            if extracted.widget_paint.is_none() {
                self.emit_node_text(
                    &node,
                    extracted,
                    &text_env,
                    None,
                    nana_ui_scene_ir::NODE_TEXT_SLOT,
                    &TextPlace {
                        transform: AffineTransform::IDENTITY,
                        clips: Arc::clone(&clips),
                        z_index: node.z_index,
                        opacity,
                    },
                    node_order,
                    changes,
                );
            }
            let page_origin = if record_on_page(&node) {
                [0., 0.]
            } else {
                [page_layout.x, page_layout.y]
            };
            let (overlay_visual_z, overlay_visual_opacity) = if let Some(overlay) =
                node.widget_meta().and_then(|w| w.floating_overlay.as_ref())
            {
                let base_z = match overlay.kind {
                    nana_ui_scene_ir::WidgetFloatingOverlayKind::AttachedPopup
                    | nana_ui_scene_ir::WidgetFloatingOverlayKind::EditorPopup => {
                        node.z_index.max(nana_ui_scene_ir::MENU_OVERLAY_Z_INDEX)
                    }
                    nana_ui_scene_ir::WidgetFloatingOverlayKind::TriggeredSurface => {
                        nana_ui_scene_ir::MENU_OVERLAY_Z_INDEX
                    }
                };
                (
                    self.resolve_overlay_mount_z(&node, base_z),
                    self.visual_ancestor_opacity(crate::scene::VisualNode::Overlay(id), false),
                )
            } else {
                (0, 1.0)
            };
            if let Some(widget_paint) = extracted.widget_paint.as_deref() {
                self.emit_widget_paint(
                    &node,
                    extracted,
                    widget_paint,
                    &text_env,
                    page_origin,
                    &clips,
                    &parent_clips,
                    opacity,
                    overlay_visual_z,
                    overlay_visual_opacity,
                    node_order,
                    changes,
                );
            } else if !self.widget_vector_paint.is_empty() {
                self.widget_vector_paint.remove(&id);
            }
            if let Some(overlay) = extracted.drop_hover {
                let radius = corner_radii(style.border_radius.unwrap_or(0.0));
                let hover_clips: Arc<[ClipRegion]> = match extracted
                    .widget_paint
                    .as_deref()
                    .and_then(|w| w.drop_hover_clip)
                {
                    Some(clip) => {
                        let mut chain = clips.to_vec();
                        chain.push(ClipRegion::axis_aligned(
                            scene_rect(clip),
                            AffineTransform::IDENTITY,
                        ));
                        chain.into()
                    }
                    None => Arc::clone(&clips),
                };
                self.insert_primitive(
                    visual_quad(
                        &VisualPrimitiveContext {
                            node: id,
                            transform: AffineTransform::IDENTITY,
                            clips: &hover_clips,
                            opacity,
                            z_index: node.z_index,
                            document_order: node_order,
                        },
                        240,
                        bounds,
                        VisualQuadStyle {
                            background: Some(overlay.fill.into()),
                            border_color: Some(overlay.border.into()),
                            border_width: 2.0,
                            corner_radius: radius,
                        },
                    ),
                    changes,
                );
            }
        }
        if let Some(built) = custom_paint {
            self.emit_custom_paint(
                &node,
                extracted,
                &built,
                &surface_clips,
                opacity,
                node_order,
                changes,
            );
        }
        self.suppressed_build_target = None;
    }

    pub(super) fn reproject_node_primitives(
        &mut self,
        id: StableNodeId,
        changes: &mut DeltaChanges,
    ) {
        self.origin_bound.remove(&id);
        self.offset_bound.remove(&id);
        let Some(node) = self.nodes.get(&id).cloned() else {
            self.suppressed_primitives.remove(&id);
            self.retire_node_primitives(id, |_| true, changes);
            return;
        };
        let local_opacity = local_opacity(&node);
        if !node.style_visible() || local_opacity <= 0.0 {
            self.suppressed_primitives.remove(&id);
            self.retire_node_primitives(id, |_| true, changes);
            return;
        }
        let inside_glyph = self.inside_ancestor_glyph_mut(&node);
        let (transform, page_layout, (_, parent_opacity, parent_clips, parent_3d)) =
            self.stands_at(&node);
        let self_backface_hidden =
            parent_3d.backface_hidden || faces_away(&node, transform, page_layout);
        let opacity = if is_opacity_group(&self.nodes, &node) {
            parent_opacity
        } else {
            parent_opacity * local_opacity
        };
        let shown = !inside_glyph && opacity > 0.0 && !self_backface_hidden;
        if !shown {
            let slots: Vec<PrimitiveId> = self.node_primitives(id).map(|(slot, _)| *slot).collect();
            if !slots.is_empty() {
                let entry = self.suppressed_primitives.entry(id).or_default();
                for slot in slots {
                    if let Some(held) = self.primitives.remove(&slot) {
                        self.ordered.remove(&held.key);
                        changes.structure_changed = true;
                        changes.frame_plan_resources_changed |=
                            super::composition::primitive_has_summary_resource(
                                &held.primitive.kind,
                            );
                        entry.primitives.push(held);
                    }
                }
            }
            return;
        }

        let node_order = self.node_order.get(&id).copied().unwrap_or_default();
        let page_origin = if record_on_page(&node) {
            [0., 0.]
        } else {
            [page_layout.x, page_layout.y]
        };
        let (overlay_visual_z, overlay_visual_opacity) =
            if let Some(overlay) = node.widget_meta().and_then(|w| w.floating_overlay.as_ref()) {
                let base_z = match overlay.kind {
                    nana_ui_scene_ir::WidgetFloatingOverlayKind::AttachedPopup
                    | nana_ui_scene_ir::WidgetFloatingOverlayKind::EditorPopup => {
                        node.z_index.max(nana_ui_scene_ir::MENU_OVERLAY_Z_INDEX)
                    }
                    nana_ui_scene_ir::WidgetFloatingOverlayKind::TriggeredSurface => {
                        nana_ui_scene_ir::MENU_OVERLAY_Z_INDEX
                    }
                };
                (
                    self.resolve_overlay_mount_z(&node, base_z),
                    self.visual_ancestor_opacity(crate::scene::VisualNode::Overlay(id), false),
                )
            } else {
                (0, 1.0)
            };
        let filter_stripped =
            is_filter_group(&self.nodes, &node) || presents_filter(&self.nodes, &node);
        let restored_filter = if filter_stripped {
            None
        } else {
            node.group_meta().and_then(|g| g.own_surface_filter)
        };

        // Its own text waits while its parent paints it.
        let text_is_parents = self.parent_already_paints_text(&node);
        let waits = |held: &RetainedPrimitive| text_is_parents && held.reproject.is_node_text;
        // Each with its place, which a kept primitive keeps; one coming back
        // from being hidden has none.
        let (mut waiting, back): (Vec<_>, Vec<_>) = self
            .suppressed_primitives
            .remove(&id)
            .map_or_else(Vec::new, |s| s.primitives)
            .into_iter()
            .partition(waits);
        let mut list: Vec<(Option<PrimitiveHandle>, RetainedPrimitive)> =
            back.into_iter().map(|held| (None, held)).collect();
        let existing_keys: Vec<PrimitiveId> =
            self.node_primitives(id).map(|(slot, _)| *slot).collect();
        for slot in existing_keys {
            if self.primitives.get(&slot).is_some_and(waits) {
                let held = self.primitives.remove(&slot).expect("asked above");
                self.ordered.remove(&held.key);
                changes.structure_changed = true;
                changes.frame_plan_resources_changed |=
                    super::composition::primitive_has_summary_resource(&held.primitive.kind);
                waiting.push(held);
            } else if let Some((handle, held)) = self.primitives.lift(&slot) {
                list.push((Some(handle), held));
            }
        }
        if !waiting.is_empty() {
            self.glyph_live.remove(&id);
            self.suppressed_primitives.insert(
                id,
                SuppressedNode {
                    primitives: waiting,
                },
            );
        }
        let mut origin_bound = false;
        let mut offset_bound = false;
        for (place, mut held) in list {
            let was_suppressed = place.is_none();
            let reproject = &held.reproject;
            // Rebase inherited clips prefix.
            let old_prefix = held.inherited_clips.min(held.primitive.clips.len());
            let new_prefix: &[ClipRegion] = match reproject.clip_mode {
                ClipMode::Parent => &parent_clips,
                ClipMode::Empty => &[],
            };
            if held.primitive.clips[..old_prefix] != *new_prefix {
                let mut chain =
                    Vec::with_capacity(new_prefix.len() + held.primitive.clips.len() - old_prefix);
                chain.extend_from_slice(new_prefix);
                chain.extend_from_slice(&held.primitive.clips[old_prefix..]);
                held.primitive.clips = chain.into();
            }
            held.inherited_clips = new_prefix.len();

            if !reproject.is_glyph_object {
                held.primitive.opacity = match reproject.opacity_mode {
                    OpacityMode::Node { scale } => (opacity * scale).clamp(0.0, 1.0),
                    OpacityMode::OverlaySurface { scale } => {
                        (overlay_visual_opacity * scale).clamp(0.0, 1.0)
                    }
                    OpacityMode::OverlayAttached { scale } => {
                        (local_opacity * overlay_visual_opacity * scale).clamp(0.0, 1.0)
                    }
                };
            }

            held.primitive.z_index = match reproject.z_mode {
                ZMode::Node { offset, min } => {
                    let mut z = node.z_index.saturating_add(offset);
                    if let Some(min_z) = min {
                        z = z.max(min_z);
                    }
                    z
                }
                ZMode::Overlay { offset, min, .. } => {
                    let mut z = overlay_visual_z.saturating_add(offset);
                    if let Some(min_z) = min {
                        z = z.max(min_z);
                    }
                    z
                }
            };
            held.primitive.document_order = node_order;
            if reproject.is_surface_quad
                && let ScenePrimitiveKind::Quad { surface, .. } = &mut held.primitive.kind
            {
                surface.filter = restored_filter;
            }
            if let Some(extra) = reproject.extra.as_ref() {
                if let Some([ax, ay, bx, by]) = extra.snap_hairline
                    && let ScenePrimitiveKind::Stroke { points, .. } = &mut held.primitive.kind
                {
                    origin_bound = true;
                    let crisp_x = |v: f32| (page_origin[0] + v).floor() + 0.5 - page_origin[0];
                    let crisp_y = |v: f32| (page_origin[1] + v).floor() + 0.5 - page_origin[1];
                    if (ax - bx).abs() < 0.01 {
                        *points = vec![[crisp_x(ax), ay], [crisp_x(bx), by]];
                    } else if (ay - by).abs() < 0.01 {
                        *points = vec![[ax, crisp_y(ay)], [bx, crisp_y(by)]];
                    }
                }
                if let Some((_, extent)) = extra.align_text_geometric_extent {
                    let base = scene_rect(Self::record_box(&node));
                    let (y, read) = self.icon_y_aligned_to_adjacent_text(&node, base, extent);
                    match read {
                        super::PlacementRead::None => {}
                        super::PlacementRead::Offset => offset_bound = true,
                        super::PlacementRead::Page => origin_bound = true,
                    }
                    held.primitive.bounds.y = y - base.y;
                }
                if let Some((local_aff, origin)) = extra.custom_local_affine {
                    let pivot = [origin[0] + page_origin[0], origin[1] + page_origin[1]];
                    let t = super::custom_paint::about_origin(local_aff, pivot);
                    origin_bound |= t != AffineTransform::IDENTITY;
                    held.primitive.transform = t;
                }
                if let Some((def_aff, origin)) = extra.custom_default_affine {
                    let pivot = [origin[0] + page_origin[0], origin[1] + page_origin[1]];
                    let t = super::custom_paint::about_origin(def_aff, pivot);
                    origin_bound = true;
                    held.primitive.transform = t;
                }
                if let Some(own) = extra.own_viewport {
                    origin_bound = true;
                    let shown = shown_of_text(
                        held.primitive.bounds,
                        own,
                        transform,
                        page_origin,
                        &parent_clips,
                    );
                    if let ScenePrimitiveKind::Text {
                        presentation: Some(presentation),
                        ..
                    } = &mut held.primitive.kind
                        && presentation.transitions.viewport != Some(shown)
                    {
                        Arc::make_mut(presentation).transitions.viewport = Some(shown);
                        if let Some((objects_presentation, objects)) =
                            self.glyph_objects.get_mut(&id)
                        {
                            *objects_presentation = Arc::clone(presentation);
                            let target = text_target(held.primitive.bounds, Some(shown));
                            for object in Arc::make_mut(objects) {
                                object.target = target;
                            }
                        }
                    }
                }
            }
            if let ScenePrimitiveKind::Text {
                presentation: Some(presentation),
                ..
            } = &held.primitive.kind
            {
                self.glyph_live.insert(id, presentation.live_until());
            }
            if reproject.is_glyph_object {
                origin_bound = true;
            }
            let new_key = paint_order::scene_order_key(
                &self.nodes,
                &self.node_order,
                &self.custom_paint,
                &mut self.rebuild_scratch,
                &held.primitive,
                Some(&held.key.stack),
            );
            let old_key = std::mem::replace(&mut held.key, new_key.clone());
            held.build = self.build;
            let in_summary =
                super::composition::primitive_has_summary_resource(&held.primitive.kind);
            // A primitive hidden until now may still be written for this
            // build: the one held then gives way, at its own place.
            let place = place.or_else(|| self.primitives.handle_of(&held.primitive.id));
            let handle = match place {
                Some(handle) if self.primitives.at(handle).is_none() => {
                    self.primitives.put_back(handle, held);
                    handle
                }
                Some(handle) => {
                    self.primitives.update(handle, |kept| *kept = held);
                    handle
                }
                None => self.primitives.insert(held),
            };
            if was_suppressed {
                changes.structure_changed = true;
                changes.frame_plan_resources_changed |= in_summary;
            } else if old_key != new_key {
                self.ordered.remove(&old_key);
                changes.structure_changed |= changes.order_reclassified
                    || (!self.custom_paint.is_empty() && node.has_custom_paint());
            } else if !self.ordered.contains_key(&new_key) {
                changes.structure_changed = true;
                changes.frame_plan_resources_changed |= in_summary;
            }
            self.ordered.insert(new_key, handle);
        }
        if origin_bound {
            self.origin_bound.insert(id);
        }
        if offset_bound {
            self.offset_bound.insert(id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_widget_paint(
        &mut self,
        node: &SceneNodeMeta,
        extracted: &ExtractedNode,
        paint: &nana_ui_scene_ir::WidgetPaintOutput,
        text_env: &NodeTextEnv<'_>,
        page_origin: [f32; 2],
        clips: &Arc<[ClipRegion]>,
        parent_clips: &Arc<[ClipRegion]>,
        opacity: f32,
        overlay_visual_z: i32,
        overlay_visual_opacity: f32,
        node_order: usize,
        changes: &mut DeltaChanges,
    ) {
        use nana_ui_scene_ir::{
            WidgetBatchColors, WidgetFloatingOverlayKind, WidgetGlyph, WidgetPaintOp,
            WidgetTaggedOp,
        };

        let id = node.id;
        let floating_kind = paint.floating_overlay.as_ref().map(|overlay| overlay.kind);
        let node_local_opacity = local_opacity(node);
        let tagged_reproject = |tagged: &WidgetTaggedOp, extra_scale: f32| -> PrimitiveReproject {
            let scale = tagged.opacity_multiplier * extra_scale;
            if tagged.in_floating_overlay {
                match floating_kind {
                    Some(WidgetFloatingOverlayKind::TriggeredSurface) => PrimitiveReproject {
                        clip_mode: ClipMode::Empty,
                        opacity_mode: OpacityMode::OverlaySurface { scale },
                        z_mode: ZMode::Overlay {
                            offset: tagged.z_offset,
                            min: tagged.min_z_index,
                            base: OverlayZBase::TriggeredSurface,
                        },
                        ..PrimitiveReproject::default()
                    },
                    Some(
                        WidgetFloatingOverlayKind::AttachedPopup
                        | WidgetFloatingOverlayKind::EditorPopup,
                    ) => PrimitiveReproject {
                        clip_mode: ClipMode::Parent,
                        opacity_mode: OpacityMode::OverlayAttached { scale },
                        z_mode: ZMode::Overlay {
                            offset: tagged.z_offset,
                            min: tagged.min_z_index,
                            base: OverlayZBase::AttachedPopup,
                        },
                        ..PrimitiveReproject::default()
                    },
                    None => PrimitiveReproject {
                        clip_mode: ClipMode::Parent,
                        opacity_mode: OpacityMode::Node { scale },
                        z_mode: ZMode::Node {
                            offset: tagged.z_offset,
                            min: tagged.min_z_index,
                        },
                        ..PrimitiveReproject::default()
                    },
                }
            } else {
                PrimitiveReproject {
                    clip_mode: ClipMode::Parent,
                    opacity_mode: OpacityMode::Node { scale },
                    z_mode: ZMode::Node {
                        offset: tagged.z_offset,
                        min: tagged.min_z_index,
                    },
                    ..PrimitiveReproject::default()
                }
            }
        };
        let resolve_placement = |tagged: &WidgetTaggedOp,
                                 force_parent_clips: bool|
         -> (AffineTransform, Arc<[ClipRegion]>, i32, f32) {
            let (base_clips, mut op_z, base_opacity) = if tagged.in_floating_overlay {
                match floating_kind {
                    Some(WidgetFloatingOverlayKind::TriggeredSurface) => (
                        Arc::from([]),
                        overlay_visual_z,
                        overlay_visual_opacity.clamp(0.0, 1.0),
                    ),
                    Some(
                        WidgetFloatingOverlayKind::AttachedPopup
                        | WidgetFloatingOverlayKind::EditorPopup,
                    ) => (
                        Arc::clone(parent_clips),
                        overlay_visual_z,
                        (node_local_opacity * overlay_visual_opacity).clamp(0.0, 1.0),
                    ),
                    None => (Arc::clone(parent_clips), node.z_index, opacity),
                }
            } else {
                let base = if force_parent_clips || tagged.use_parent_clips {
                    parent_clips
                } else {
                    clips
                };
                let mut z = node.z_index.saturating_add(tagged.z_offset);
                if let Some(min_z) = tagged.min_z_index {
                    z = z.max(min_z);
                }
                (Arc::clone(base), z, opacity)
            };
            if tagged.in_floating_overlay && (tagged.z_offset != 0 || tagged.min_z_index.is_some())
            {
                op_z = op_z.saturating_add(tagged.z_offset);
                if let Some(min_z) = tagged.min_z_index {
                    op_z = op_z.max(min_z);
                }
            }
            let op_clips = if tagged.extra_clip.is_some() || tagged.rounded_extra_clip.is_some() {
                let mut chain = base_clips.to_vec();
                if let Some(extra) = tagged.extra_clip {
                    chain.push(ClipRegion::axis_aligned(
                        scene_rect(extra),
                        AffineTransform::IDENTITY,
                    ));
                }
                if let Some((clip, radius)) = tagged.rounded_extra_clip {
                    chain.push(ClipRegion::rounded(
                        scene_rect(clip),
                        AffineTransform::IDENTITY,
                        radius,
                    ));
                }
                chain.into()
            } else {
                base_clips
            };
            let op_transform = if let Some([tx, ty]) = tagged.local_translation {
                AffineTransform::from_matrix([1.0, 0.0, 0.0, 1.0, tx, ty])
            } else {
                AffineTransform::IDENTITY
            };
            let op_opacity = if (tagged.opacity_multiplier - 1.0).abs() > f32::EPSILON {
                (base_opacity * tagged.opacity_multiplier).clamp(0.0, 1.0)
            } else {
                base_opacity
            };
            (op_transform, op_clips, op_z, op_opacity)
        };
        let mut vectors: Vec<(
            u64,
            nana_ui_scene_ir::LayoutBox,
            Arc<nana_ui_scene_ir::PaintRecording>,
        )> = Vec::new();
        for tagged in &paint.ops {
            let slot = tagged.slot;
            match &tagged.op {
                WidgetPaintOp::Quad(quad) => {
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, quad.use_parent_clips);
                    let visual_context = VisualPrimitiveContext {
                        node: id,
                        transform: op_transform,
                        clips: &op_clips,
                        opacity: op_opacity,
                        z_index,
                        document_order: node_order,
                    };
                    let mut primitive = visual_quad(
                        &visual_context,
                        slot,
                        scene_rect(quad.rect),
                        VisualQuadStyle {
                            background: quad.fill,
                            border_color: quad.border.map(|(color, _)| color),
                            border_width: quad.border.map_or(0.0, |(_, width)| width),
                            corner_radius: quad.corner_radius,
                        },
                    );
                    primitive.outside_own_layer = quad.outside_own_layer;
                    if let ScenePrimitiveKind::Quad {
                        shadow, surface, ..
                    } = &mut primitive.kind
                    {
                        if let Some(elevation) = quad.elevation {
                            *shadow = Some(elevation);
                        }
                        if let Some(image) = &quad.content_image {
                            surface.content_image = Some(image.clone());
                        }
                        if let Some(image) = &quad.background_image {
                            surface.background_image = Some(image.clone());
                        }
                        if quad.backdrop_blur > 0.0 {
                            let blur = nana_ui_core::BackdropFilter {
                                blur_radius: quad
                                    .backdrop_blur
                                    .clamp(0.0, nana_ui_core::BackdropFilter::MAX_BLUR_RADIUS),
                                saturate: 1.0,
                            };
                            if blur.is_active() {
                                surface.backdrop_filter = Some(blur);
                            }
                        }
                    }
                    self.insert_primitive_with_reproject(
                        primitive,
                        tagged_reproject(tagged, 1.0),
                        changes,
                    );
                }
                WidgetPaintOp::QuadBatch(batch) => {
                    if batch.rects.is_empty() {
                        continue;
                    }
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    let batch_reproject = tagged_reproject(tagged, 1.0);
                    match &batch.colors {
                        WidgetBatchColors::Uniform(color) | WidgetBatchColors::Selection(color) => {
                            let visual_context = VisualPrimitiveContext {
                                node: id,
                                transform: op_transform,
                                clips: &op_clips,
                                opacity: op_opacity,
                                z_index,
                                document_order: node_order,
                            };
                            let primitive = visual_quad_batch(
                                &visual_context,
                                slot,
                                batch.rects.iter().copied().map(scene_rect),
                                VisualQuadStyle {
                                    background: Some(*color),
                                    border_color: batch.border.map(|(color, _)| color),
                                    border_width: batch.border.map_or(0.0, |(_, width)| width),
                                    corner_radius: batch.corner_radius,
                                },
                            );
                            self.insert_primitive_with_reproject(
                                primitive,
                                batch_reproject,
                                changes,
                            );
                        }
                        WidgetBatchColors::None => {
                            let visual_context = VisualPrimitiveContext {
                                node: id,
                                transform: op_transform,
                                clips: &op_clips,
                                opacity: op_opacity,
                                z_index,
                                document_order: node_order,
                            };
                            self.insert_primitive_with_reproject(
                                visual_quad_batch(
                                    &visual_context,
                                    slot,
                                    batch.rects.iter().copied().map(scene_rect),
                                    VisualQuadStyle {
                                        background: None,
                                        border_color: batch.border.map(|(color, _)| color),
                                        border_width: batch.border.map_or(0.0, |(_, width)| width),
                                        corner_radius: batch.corner_radius,
                                    },
                                ),
                                batch_reproject,
                                changes,
                            );
                        }
                        WidgetBatchColors::PerQuad(colors) => {
                            let visual_context = VisualPrimitiveContext {
                                node: id,
                                transform: op_transform,
                                clips: &op_clips,
                                opacity: op_opacity,
                                z_index,
                                document_order: node_order,
                            };
                            self.insert_primitive_with_reproject(
                                visual_quad_color_batch(
                                    &visual_context,
                                    slot,
                                    batch
                                        .rects
                                        .iter()
                                        .copied()
                                        .map(scene_rect)
                                        .zip(colors.iter().copied()),
                                    VisualQuadStyle {
                                        background: None,
                                        border_color: batch.border.map(|(color, _)| color),
                                        border_width: batch.border.map_or(0.0, |(_, width)| width),
                                        corner_radius: batch.corner_radius,
                                    },
                                ),
                                batch_reproject,
                                changes,
                            );
                        }
                    }
                }
                WidgetPaintOp::IconBatch {
                    rects, icon, color, ..
                } => {
                    if rects.is_empty() {
                        continue;
                    }
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    let visual_context = VisualPrimitiveContext {
                        node: id,
                        transform: op_transform,
                        clips: &op_clips,
                        opacity: op_opacity,
                        z_index,
                        document_order: node_order,
                    };
                    self.insert_primitive_with_reproject(
                        batch_primitive(
                            &visual_context,
                            slot,
                            rects.iter().copied().map(scene_rect).collect(),
                            |bounds| ScenePrimitiveKind::IconBatch {
                                bounds,
                                icon: *icon,
                                color: *color,
                            },
                        ),
                        tagged_reproject(tagged, 1.0),
                        changes,
                    );
                }
                WidgetPaintOp::Text(text) => {
                    let (transform, clips, z_index, opacity) = resolve_placement(tagged, false);
                    self.emit_text_run(
                        node,
                        extracted,
                        text,
                        false,
                        false,
                        slot,
                        TextPlace {
                            transform,
                            clips,
                            z_index,
                            opacity,
                        },
                        tagged_reproject(tagged, 1.0),
                        node_order,
                        changes,
                    );
                }
                WidgetPaintOp::NodeText(node_text) => {
                    use nana_ui_scene_ir::{NodeTextAdopt, NodeTextBounds, NodeTextClip};
                    let (transform, clips, z_index, opacity) = resolve_placement(tagged, false);
                    let place = TextPlace {
                        transform,
                        clips,
                        z_index,
                        opacity,
                    };
                    let at = match node_text.bounds {
                        NodeTextBounds::At(at) => Some(at),
                        NodeTextBounds::ContentBox => None,
                    };
                    match node_text.style.as_deref() {
                        None => self.emit_node_text(
                            node, extracted, text_env, at, slot, &place, node_order, changes,
                        ),
                        // The component's typography over the node's
                        // string: the glyph run alone.
                        Some(style) => {
                            if let Some(content) = extracted.text.as_ref() {
                                let bounds = at.unwrap_or_else(|| {
                                    let content = node_content_box(extracted, text_env.bounds);
                                    LayoutBox {
                                        x: content.x,
                                        y: content.y,
                                        width: content.width,
                                        height: content.height,
                                    }
                                });
                                let text = style.text(bounds, content.value.clone());
                                let adopt = match node_text.adopt {
                                    NodeTextAdopt::Always => true,
                                    NodeTextAdopt::WhenRich => {
                                        extracted.rich_text.is_some() || !node.children.is_empty()
                                    }
                                };
                                self.emit_text_run(
                                    node,
                                    extracted,
                                    &text,
                                    adopt,
                                    node_text.clip == NodeTextClip::OnOverflow,
                                    slot,
                                    place,
                                    tagged_reproject(tagged, 1.0),
                                    node_order,
                                    changes,
                                );
                            }
                        }
                    }
                }
                WidgetPaintOp::FocusRing {
                    bounds: ring_bounds,
                    color,
                    extra_outset,
                } => {
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, true);
                    let (ring_rect, ring_style) = focus_ring_quad(
                        &extracted.source_style.layout,
                        scene_rect(*ring_bounds),
                        self.focus_ring,
                        *extra_outset,
                        *color,
                    );
                    let visual_context = VisualPrimitiveContext {
                        node: id,
                        transform: op_transform,
                        clips: &op_clips,
                        opacity: op_opacity,
                        z_index,
                        document_order: node_order,
                    };
                    self.insert_primitive_with_reproject(
                        visual_quad(&visual_context, slot, ring_rect, ring_style),
                        tagged_reproject(tagged, 1.0),
                        changes,
                    );
                }
                WidgetPaintOp::Icon(icon) => {
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    let mut icon_bounds = scene_rect(icon.bounds);
                    let mut reproject = tagged_reproject(tagged, 1.0);
                    if icon.align_to_adjacent_text {
                        let base = scene_rect(Self::record_box(node));
                        let (y, read) =
                            self.icon_y_aligned_to_adjacent_text(node, base, icon_bounds.height);
                        match read {
                            super::PlacementRead::None => {}
                            super::PlacementRead::Offset => {
                                self.offset_bound.insert(id);
                            }
                            super::PlacementRead::Page => {
                                self.origin_bound.insert(id);
                            }
                        }
                        icon_bounds.y = y - base.y;
                        reproject.extra = Some(Box::new(PrimitiveExtraReproject {
                            snap_hairline: None,
                            align_text_geometric_extent: Some((base.y, icon_bounds.height)),
                            custom_local_affine: None,
                            custom_default_affine: None,
                            own_viewport: None,
                        }));
                    }
                    // An icon op with no colour takes the node's text colour.
                    let color = icon.color.or(extracted
                        .style
                        .paint_colors
                        .color
                        .or(extracted.style.color.map(nana_ui_core::PaintColor::srgb)));
                    let kind = match icon.glyph {
                        WidgetGlyph::Icon(glyph) => ScenePrimitiveKind::Icon { icon: glyph, color },
                        WidgetGlyph::Spinner { phase } => {
                            ScenePrimitiveKind::Spinner { phase, color }
                        }
                    };
                    self.insert_primitive_with_reproject(
                        ScenePrimitive {
                            id: PrimitiveId { node: id, slot },
                            node: id,
                            bounds: icon_bounds,
                            transform: op_transform,
                            clips: op_clips,
                            opacity: op_opacity,
                            z_index,
                            document_order: node_order,
                            outside_own_layer: false,
                            kind,
                        },
                        reproject,
                        changes,
                    );
                }
                WidgetPaintOp::Image(image) => {
                    if image.source.is_empty() {
                        continue;
                    }
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    self.insert_primitive_with_reproject(
                        ScenePrimitive {
                            id: PrimitiveId { node: id, slot },
                            node: id,
                            bounds: scene_rect(image.bounds),
                            transform: op_transform,
                            clips: op_clips,
                            opacity: op_opacity * image.opacity,
                            z_index,
                            document_order: node_order,
                            outside_own_layer: false,
                            kind: ScenePrimitiveKind::HostTexture {
                                texture: SceneHostTexture {
                                    fit: image.fit,
                                    sampling: image.sampling,
                                    ..SceneHostTexture::new(Arc::clone(&image.source))
                                },
                                mask: None,
                                corner_radius: image.corner_radius,
                            },
                        },
                        tagged_reproject(tagged, image.opacity),
                        changes,
                    );
                }
                WidgetPaintOp::Stroke(stroke) => {
                    if stroke.points.len() < 2 {
                        continue;
                    }
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    let mut reproject = tagged_reproject(tagged, 1.0);
                    let points = if stroke.snap_hairline && stroke.points.len() == 2 {
                        self.origin_bound.insert(id);
                        let [a, b] = [stroke.points[0], stroke.points[1]];
                        reproject.extra = Some(Box::new(PrimitiveExtraReproject {
                            snap_hairline: Some([a[0], a[1], b[0], b[1]]),
                            align_text_geometric_extent: None,
                            custom_local_affine: None,
                            custom_default_affine: None,
                            own_viewport: None,
                        }));
                        let crisp_x = |v: f32| (page_origin[0] + v).floor() + 0.5 - page_origin[0];
                        let crisp_y = |v: f32| (page_origin[1] + v).floor() + 0.5 - page_origin[1];
                        if (a[0] - b[0]).abs() < 0.01 {
                            vec![[crisp_x(a[0]), a[1]], [crisp_x(b[0]), b[1]]]
                        } else if (a[1] - b[1]).abs() < 0.01 {
                            vec![[a[0], crisp_y(a[1])], [b[0], crisp_y(b[1])]]
                        } else {
                            stroke.points.clone()
                        }
                    } else {
                        stroke.points.clone()
                    };
                    let (mut min_x, mut min_y, mut max_x, mut max_y) = (
                        f32::INFINITY,
                        f32::INFINITY,
                        f32::NEG_INFINITY,
                        f32::NEG_INFINITY,
                    );
                    for &[x, y] in &points {
                        min_x = min_x.min(x);
                        min_y = min_y.min(y);
                        max_x = max_x.max(x);
                        max_y = max_y.max(y);
                    }
                    let pad = stroke.width.max(1.0);
                    let stroke_bounds = SceneRect {
                        x: min_x - pad,
                        y: min_y - pad,
                        width: (max_x - min_x) + pad * 2.0,
                        height: (max_y - min_y) + pad * 2.0,
                    };
                    let visual_context = VisualPrimitiveContext {
                        node: id,
                        transform: op_transform,
                        clips: &op_clips,
                        opacity: op_opacity,
                        z_index,
                        document_order: node_order,
                    };
                    let mut primitive = visual_stroke(
                        &visual_context,
                        slot,
                        stroke_bounds,
                        points,
                        stroke.width,
                        stroke.color,
                    );
                    if let ScenePrimitiveKind::Stroke { cap, pattern, .. } = &mut primitive.kind {
                        *cap = match stroke.cap {
                            nana_ui_scene_ir::LineCap::Butt => StrokeCap::Butt,
                            nana_ui_scene_ir::LineCap::Round => StrokeCap::Round,
                            nana_ui_scene_ir::LineCap::Square => StrokeCap::Square,
                        };
                        if let Some(dash) = &stroke.dash {
                            *pattern = Some(Box::new(StrokePattern {
                                dash: dash.clone(),
                                ..Default::default()
                            }));
                        }
                    }
                    self.insert_primitive_with_reproject(primitive, reproject, changes);
                }
                WidgetPaintOp::Vector { bounds, recording } => {
                    vectors.push((tagged.slot, *bounds, Arc::clone(recording)));
                }
                WidgetPaintOp::CustomGpu {
                    bounds,
                    node: custom,
                } => {
                    let (op_transform, op_clips, z_index, op_opacity) =
                        resolve_placement(tagged, false);
                    if let Some(until) = custom.transition_until()
                        && until > std::time::Duration::ZERO
                    {
                        self.gpu_payload_live.insert(id, until);
                    }
                    self.insert_primitive_with_reproject(
                        ScenePrimitive {
                            id: PrimitiveId { node: id, slot },
                            node: id,
                            bounds: scene_rect(*bounds),
                            transform: op_transform,
                            clips: op_clips,
                            opacity: op_opacity,
                            z_index,
                            document_order: node_order,
                            outside_own_layer: false,
                            kind: ScenePrimitiveKind::from_gpu_node(
                                custom.clone(),
                                extracted.source_style.layout.paint.mask.clone(),
                                [0.0; 4],
                            ),
                        },
                        tagged_reproject(tagged, 1.0),
                        changes,
                    );
                }
            }
        }
        if vectors.is_empty() {
            if !self.widget_vector_paint.is_empty() {
                self.widget_vector_paint.remove(&id);
            }
        } else {
            self.emit_widget_vector_paint(
                node, extracted, &vectors, clips, opacity, node_order, changes,
            );
        }
    }

    /// The node's own text: its glyphs at `slot`, and with them what only
    /// the node's text has — rich span backgrounds, the document selection,
    /// the glyph presentation, a rich editor's marks, inline objects.
    ///
    /// This is the one place a node's text is laid out from the node's own
    /// style and its retained layout. `at` places it in a box other than
    /// the node's content box.
    #[allow(clippy::too_many_arguments)]
    fn emit_node_text(
        &mut self,
        node: &SceneNodeMeta,
        extracted: &ExtractedNode,
        env: &NodeTextEnv<'_>,
        at: Option<LayoutBox>,
        slot: u64,
        place: &TextPlace,
        node_order: usize,
        changes: &mut DeltaChanges,
    ) {
        // Text its parent paints is built and held aside: the parent can
        // stop painting it without this node being extracted again.
        let waits = self.parent_already_paints_text(node);
        let target = self.suppressed_build_target;
        if waits {
            self.suppressed_build_target = Some(node.id);
        }
        self.emitting_node_text = true;
        self.emit_own_text(node, extracted, env, at, slot, place, node_order, changes);
        self.emitting_node_text = false;
        self.suppressed_build_target = target;
        if waits {
            self.glyph_live.remove(&node.id);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_own_text(
        &mut self,
        node: &SceneNodeMeta,
        extracted: &ExtractedNode,
        env: &NodeTextEnv<'_>,
        at: Option<LayoutBox>,
        slot: u64,
        place: &TextPlace,
        node_order: usize,
        changes: &mut DeltaChanges,
    ) {
        let Some(text) = extracted.text.as_ref().filter(|text| {
            // An empty rich editor has no glyphs but still its caret.
            !text.value.is_empty() || extracted.rich_editor.is_some()
        }) else {
            return;
        };
        let id = node.id;
        let style = extracted.source_style.layout.as_ref();
        let bounds = env.bounds;
        let clips = &place.clips;
        let opacity = place.opacity;
        let z_index = place.z_index;
        let mut text_bounds = node_content_box(extracted, bounds);
        // A checkbox's label sits where layout published its
        // `TextContent` part, beside the indicator part; the scene
        // keeps no copy of the indicator's room.
        if let Some(at) = at {
            text_bounds = scene_rect(at);
        }
        // A rich editor is a text node, so its own scroll translates
        // glyphs and marks together; the surrounding chrome stays put.
        if extracted.rich_editor.is_some() {
            text_bounds.x -= node.scroll_offset.x;
            text_bounds.y -= node.scroll_offset.y;
        }
        if let (Some(rich), Some(layout)) = (&extracted.rich_text, &extracted.text_layout)
            && rich.text() == text.value.as_str()
        {
            let backgrounds = crate::scene::rich_span_background_primitives(
                &VisualPrimitiveContext {
                    node: id,
                    transform: place.transform,
                    clips,
                    opacity,
                    z_index,
                    document_order: node_order,
                },
                text_bounds,
                extracted.source_style.text_vertical_alignment,
                layout,
                rich,
            );
            for primitive in backgrounds {
                self.insert_primitive(primitive, changes);
            }
        }
        if !extracted.document_text_selection.is_empty() {
            // Slot 1 sits under the glyph run at slot 2 (same as
            // TextInput selection): CSS `::selection` background is
            // behind text; span color still tints the glyphs.
            let mut selection = visual_quad_batch(
                &VisualPrimitiveContext {
                    node: id,
                    transform: place.transform,
                    clips,
                    opacity,
                    z_index,
                    document_order: node_order,
                },
                // Not slot 1: that is the custom-render primitive's,
                // and `insert_primitive` would have one silently
                // replace the other on any node that has both.
                collection_slot(DOCUMENT_TEXT_SELECTION, DOCUMENT_SELECTION_INDEX),
                extracted
                    .document_text_selection
                    .iter()
                    .map(|line| SceneRect {
                        x: text_bounds.x + line.x,
                        y: text_bounds.y + line.y,
                        width: line.width,
                        height: line.height,
                    }),
                VisualQuadStyle::solid(extracted.document_text_selection_color),
            );
            if let ScenePrimitiveKind::QuadBatch { background, .. } = &mut selection.kind {
                *background = extracted
                    .style
                    .paint_colors
                    .selection_background
                    .or(*background);
            }
            self.insert_primitive(selection, changes);
        }
        // Presentation only: the painter samples it on the motion
        // clock; the scene keeps asking for frames while it moves.
        let mut glyph_presentation =
            extracted
                .glyph_presentation
                .as_ref()
                .and_then(|presentation| {
                    crate::scene::SceneGlyphPresentation::new(
                        text.value.as_str(),
                        extracted.rich_text.as_ref(),
                        presentation,
                        extracted.style.writing_mode,
                    )
                });
        let mut own_viewport = None;
        if let Some(presentation) = &mut glyph_presentation {
            if (presentation.transitions.entrance.is_some()
                || presentation.transitions.exit.is_some())
                && presentation.transitions.viewport.is_none()
            {
                let mut own = text_bounds;
                for clip in env.overflow.iter().chain(env.clip_path.iter()) {
                    if let Some(rect) = super::visibility::transform(clip.bounds, clip.transform) {
                        own = clipped_to(own, rect);
                    }
                }
                own_viewport = Some(own);
                // Inherited clips are on the page; the text is where
                // its node stands, which a move changes.
                let origin = self.rebuild_paint_origin(node);
                self.origin_bound.insert(id);
                Arc::make_mut(presentation).transitions.viewport = Some(shown_of_text(
                    text_bounds,
                    own,
                    env.transform,
                    origin,
                    env.parent_clips,
                ));
            }
            self.glyph_live.insert(id, presentation.live_until());
        }
        let editor_marks = extracted
            .rich_editor
            .as_ref()
            .zip(extracted.text_layout.as_ref())
            .map(|(marks, layout)| {
                let caret_color = extracted
                    .style
                    .paint_colors
                    .color
                    .map(nana_ui_core::PaintColor::to_srgb)
                    .or(extracted.style.color)
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                crate::scene::rich_editor_mark_primitives(
                    &VisualPrimitiveContext {
                        node: id,
                        transform: place.transform,
                        clips,
                        opacity,
                        z_index,
                        document_order: node_order,
                    },
                    text_bounds,
                    extracted.source_style.text_vertical_alignment,
                    layout,
                    marks,
                    extracted.document_text_selection_color,
                    extracted.style.paint_colors.selection_background,
                    caret_color,
                    extracted.style.paint_colors.color,
                )
            });
        let (editor_selection, editor_caret) = editor_marks.unwrap_or_default();
        for primitive in editor_selection {
            self.insert_primitive(primitive, changes);
        }
        let glyphs = (!text.value.is_empty()).then(|| ScenePrimitive {
            id: PrimitiveId { node: id, slot },
            node: id,
            bounds: text_bounds,
            transform: place.transform,
            clips: clips.clone(),
            opacity,
            z_index,
            document_order: node_order,
            outside_own_layer: false,
            kind: ScenePrimitiveKind::Text {
                content: text.value.clone(),
                color: extracted
                    .style
                    .paint_colors
                    .color
                    .or(extracted.style.color.map(nana_ui_core::PaintColor::srgb)),
                vertical_alignment: extracted.source_style.text_vertical_alignment,
                spans: crate::scene::rich_fill_spans(
                    text.value.as_str(),
                    extracted.rich_text.as_ref(),
                    scene_text_spans(extracted, &text.value, WidgetTextSpans::NodeIfSameText),
                ),
                layout: extracted.text_layout.clone(),
                fallback: (!extracted.text_layout.as_ref().is_some_and(|retained| {
                    crate::scene::retained_text_layout_matches_box(retained, text_bounds)
                }))
                .then(|| {
                    Box::new(FallbackTextSpec {
                        size: extracted.style.font_size,
                        weight: extracted.style.font_weight,
                        family: extracted.style.font_family.as_deref().map(str::to_owned),
                        line_height: extracted.style.line_height,
                        letter_spacing: extracted.style.letter_spacing,
                        wrap: style.text_wraps(),
                        ellipsis: style.uses_text_ellipsis(),
                        max_lines: style.resolved_line_clamp(),
                        horizontal_alignment: extracted.source_style.text_horizontal_alignment,
                        italic: extracted.style.italic,
                        wrap_break: style.text_wrap_break(),
                        opentype: SceneTextOpenType {
                            // What this node was *measured* with, carried by
                            // the Runtime rather than re-derived here: a
                            // renderer that lays the text out again has to
                            // reach the same answer, and neither `white-space`
                            // nor "is this a multiline editor" is visible from
                            // the scene.
                            preserve_lines: extracted.text_preserve_lines,
                            ..SceneTextOpenType::from_computed(&extracted.style)
                        },
                    })
                }),
                // Decorations, outline and shadows are drawn by the
                // text painter from the paragraph's own lines and
                // runs, not as strokes across the whole box.
                rich: crate::scene::SceneRichPaint::from_base(
                    crate::scene::SceneTextEffects {
                        // Inherited, unlike the rest of the node's
                        // own CSS effects.
                        emphasis_color: extracted.style.text_emphasis.color.paint(),
                        ..crate::scene::css_text_effects(style)
                    },
                    extracted.rich_text.as_ref(),
                ),
                presentation: glyph_presentation.clone(),
            },
        });
        if let Some(glyphs) = glyphs {
            self.insert_primitive_with_reproject(
                glyphs,
                PrimitiveReproject {
                    extra: own_viewport.map(|own| {
                        Box::new(PrimitiveExtraReproject {
                            snap_hairline: None,
                            align_text_geometric_extent: None,
                            custom_local_affine: None,
                            custom_default_affine: None,
                            own_viewport: Some(own),
                        })
                    }),
                    ..PrimitiveReproject::default()
                },
                changes,
            );
        }
        if let (Some(rich), Some(layout)) = (&extracted.rich_text, &extracted.text_layout)
            && !rich.objects().is_empty()
        {
            let objects = inline_object_primitives(
                &VisualPrimitiveContext {
                    node: id,
                    transform: place.transform,
                    clips,
                    opacity,
                    z_index,
                    document_order: node_order,
                },
                text_bounds,
                extracted.source_style.text_vertical_alignment,
                layout,
                rich,
                extracted
                    .rich_editor
                    .as_ref()
                    .is_some_and(|marks| marks.show_editor_objects),
            );
            if let Some(presentation) = &glyph_presentation {
                use unicode_segmentation::UnicodeSegmentation;
                let content = text.value.as_str();
                let held: Vec<crate::scene::GlyphObject> = objects
                    .iter()
                    .filter_map(|primitive| {
                        // A tag's pill and a label's picture move with
                        // their object too.
                        let index = (primitive.id.slot & 0xffff_ffff) as usize
                            & (crate::scene::RICH_TAG_BASE - 1);
                        let placed = layout.layout.objects.get(index)?;
                        Some(crate::scene::GlyphObject {
                            slot: primitive.id.slot,
                            target: text_target(text_bounds, presentation.transitions.viewport),
                            ordinal: content
                                .get(..placed.offset)
                                .map_or(0, |before| before.graphemes(true).count())
                                as u32,
                            center: [
                                primitive.bounds.x + primitive.bounds.width * 0.5,
                                primitive.bounds.y + primitive.bounds.height * 0.5,
                            ],
                            opacity: primitive.opacity,
                            transform: primitive.transform,
                        })
                    })
                    .collect();
                self.glyph_objects
                    .insert(id, (Arc::clone(presentation), held.into()));
                // They turn about centres on the page.
                self.origin_bound.insert(id);
            }
            let obj_reproject = PrimitiveReproject {
                is_glyph_object: true,
                ..PrimitiveReproject::default()
            };
            for primitive in objects {
                self.insert_primitive_with_reproject(primitive, obj_reproject.clone(), changes);
            }
        }
        if let Some(caret) = editor_caret {
            self.insert_primitive(caret, changes);
        }
    }

    /// One run of text a component places: shaped from the run's own
    /// string and style. `adopt_layout` has it stand in for the node's
    /// text instead, with the node's retained layout and every CSS text
    /// effect; `clip_overflow` then cuts it to its box when that layout
    /// overflows, or when there is none.
    #[allow(clippy::too_many_arguments)]
    fn emit_text_run(
        &mut self,
        node: &SceneNodeMeta,
        extracted: &ExtractedNode,
        text: &nana_ui_scene_ir::WidgetText,
        adopt_layout: bool,
        clip_overflow: bool,
        slot: u64,
        place: TextPlace,
        reproject: PrimitiveReproject,
        node_order: usize,
        changes: &mut DeltaChanges,
    ) {
        let id = node.id;
        let TextPlace {
            transform: op_transform,
            clips: mut op_clips,
            z_index,
            opacity: op_opacity,
        } = place;
        // A text op with no colour takes the node's text colour.
        let text_color = text.color.or(extracted
            .style
            .paint_colors
            .color
            .or(extracted.style.color.map(nana_ui_core::PaintColor::srgb)));
        let spans = if text.spans == WidgetTextSpans::None {
            Vec::new()
        } else {
            let base = super::scene_text_spans(extracted, text.content.as_str(), text.spans);
            if let Some(rich) = text.rich_text.as_ref() {
                crate::scene::rich_fill_spans(text.content.as_str(), Some(rich), base)
            } else {
                base
            }
        };
        let unstyled = text.inherit == WidgetTextInherit::None;
        let unstyled_decor = text.inherit != WidgetTextInherit::Node;
        let retained = adopt_layout
            .then_some(extracted.text_layout.as_ref())
            .flatten();
        let mut text_bounds = scene_rect(text.bounds);
        if let Some(retained) = retained
            && !retained.layout.is_vertical()
            && retained.layout.constraints.max_width_px != Some(text.bounds.width)
        {
            text_bounds.x -= retained.layout.bounds.x;
            text_bounds.width = retained
                .layout
                .constraints
                .max_width_px
                .unwrap_or(text_bounds.width);
        }
        if clip_overflow && retained.is_none_or(|r| r.layout.overflow != Default::default()) {
            let mut clipped = op_clips.to_vec();
            clipped.push(ClipRegion::axis_aligned(
                scene_rect(text.bounds),
                op_transform,
            ));
            op_clips = clipped.into();
        }
        let text_shadow = if unstyled_decor {
            None
        } else {
            extracted.source_style.layout.paint.primary_text_shadow()
        };
        let needs_fallback = !retained.is_some_and(|layout| {
            crate::scene::retained_text_layout_matches_box(layout, text_bounds)
        });
        let fallback = needs_fallback.then(|| {
            let mut opentype = if unstyled_decor {
                SceneTextOpenType::default()
            } else {
                SceneTextOpenType {
                    preserve_lines: text.preserve_lines.unwrap_or(extracted.text_preserve_lines),
                    ..SceneTextOpenType::from_computed(&extracted.style)
                }
            };
            if text.writing == WidgetTextWriting::Horizontal {
                opentype.writing_mode = nana_ui_core::WritingModeSpec::HorizontalTb;
            }
            Box::new(FallbackTextSpec {
                size: text.font_size,
                weight: text.font_weight,
                family: text.font_family.as_deref().map(str::to_owned).or_else(|| {
                    (!unstyled)
                        .then(|| extracted.style.font_family.as_deref().map(str::to_owned))
                        .flatten()
                }),
                line_height: text.line_height.unwrap_or_else(|| {
                    (!unstyled).then_some(extracted.style.line_height).flatten()
                }),
                letter_spacing: if unstyled {
                    0.0
                } else {
                    extracted.style.letter_spacing
                },
                wrap: text.wrap,
                ellipsis: text.ellipsis,
                max_lines: text.max_lines.and_then(|n| u16::try_from(n).ok()),
                horizontal_alignment: text.horizontal_alignment,
                italic: if unstyled_decor {
                    false
                } else {
                    text.italic.unwrap_or(extracted.style.italic)
                },
                wrap_break: if unstyled_decor {
                    nana_ui_core::TextWrapBreak::Word
                } else {
                    extracted.source_style.layout.text_wrap_break()
                },
                opentype,
            })
        });
        self.insert_primitive_with_reproject(
            ScenePrimitive {
                id: PrimitiveId { node: id, slot },
                node: id,
                bounds: text_bounds,
                transform: op_transform,
                clips: op_clips,
                opacity: op_opacity,
                z_index,
                document_order: node_order,
                outside_own_layer: false,
                kind: ScenePrimitiveKind::Text {
                    content: text.content.clone(),
                    color: text_color,
                    vertical_alignment: text.vertical_alignment,
                    spans,
                    layout: retained.cloned(),
                    fallback,
                    // A component's own text draws its node's
                    // first shadow and no other effect; text
                    // standing in for the node's content draws
                    // them all.
                    rich: if adopt_layout {
                        crate::scene::SceneRichPaint::from_base(
                            crate::scene::css_text_effects(&extracted.source_style.layout),
                            extracted.rich_text.as_ref(),
                        )
                    } else {
                        text_shadow.and_then(crate::scene::SceneRichPaint::from_text_shadow)
                    },
                    presentation: None,
                },
            },
            reproject,
            changes,
        );
    }
}

/// The node's content box in its own coordinates, `bounds` being its
/// border box: where its text goes unless a visual places it elsewhere.
fn node_content_box(node: &ExtractedNode, bounds: SceneRect) -> SceneRect {
    let style = node.source_style.layout.as_ref();
    let padding = style.resolved_padding_against(Some(bounds.width));
    let border = style.resolved_border_width();
    SceneRect {
        x: bounds.x + border + padding.left,
        y: bounds.y + border + padding.top,
        width: (bounds.width - border * 2.0 - padding.left - padding.right).max(0.0),
        height: (bounds.height - border * 2.0 - padding.top - padding.bottom).max(0.0),
    }
}

/// Whether `node`, drawn through `transform` at `layout` on the page, shows
/// a back face it does not paint.
fn faces_away(node: &SceneNodeMeta, transform: AffineTransform, layout: LayoutBox) -> bool {
    node.hides_backface()
        && nana_ui_core::is_projective_backface(
            transform.0,
            transform.1,
            layout.x + layout.width * 0.5,
            layout.y + layout.height * 0.5,
        )
}

/// What `rect` leaves of `of`.
fn clipped_to(of: SceneRect, rect: SceneRect) -> SceneRect {
    let x = of.x.max(rect.x);
    let y = of.y.max(rect.y);
    let right = (of.x + of.width).min(rect.x + rect.width);
    let bottom = (of.y + of.height).min(rect.y + rect.height);
    SceneRect {
        x,
        y,
        width: (right - x).max(0.),
        height: (bottom - y).max(0.),
    }
}

/// What shows of a text, from the corner of its box `bounds`: what its
/// node's own clips leave of it, `own`, cut by the clips inherited on the
/// page, for a node drawn through `transform` about `origin`.
fn shown_of_text(
    bounds: SceneRect,
    own: SceneRect,
    transform: AffineTransform,
    [ox, oy]: [f32; 2],
    inherited: &[ClipRegion],
) -> nana_ui_core::LogicalRect {
    let mut shown = own;
    if let Some(inverse) =
        invert_affine(transform.then(AffineTransform::from_matrix([1.0, 0.0, 0.0, 1.0, ox, oy])))
    {
        for clip in inherited {
            if let Some(rect) =
                super::visibility::transform(clip.bounds, inverse.then(clip.transform))
            {
                shown = clipped_to(shown, rect);
            }
        }
    }
    nana_ui_core::LogicalRect::new(
        shown.x - bounds.x,
        shown.y - bounds.y,
        shown.width,
        shown.height,
    )
}

/// What the masks of a text in `bounds` span, in its node's coordinates.
fn text_target(bounds: SceneRect, viewport: Option<nana_ui_core::LogicalRect>) -> SceneRect {
    viewport.map_or(bounds, |r| SceneRect {
        x: bounds.x + r.x,
        y: bounds.y + r.y,
        width: r.width,
        height: r.height,
    })
}

/// What a node's build knows that placing its text reads.
struct NodeTextEnv<'a> {
    /// The node's border box in its own coordinates.
    bounds: SceneRect,
    /// The node's transform on the page, its ancestors' included.
    transform: AffineTransform,
    parent_clips: &'a [ClipRegion],
    overflow: &'a Option<ClipRegion>,
    clip_path: &'a Option<ClipRegion>,
}

/// Where one text primitive goes among its node's.
struct TextPlace {
    transform: AffineTransform,
    clips: Arc<[ClipRegion]>,
    z_index: i32,
    opacity: f32,
}

fn invert_affine(transform: AffineTransform) -> Option<AffineTransform> {
    if transform.is_projective() {
        return None;
    }
    let [a, b, c, d, e, f] = transform.0;
    let det = a * d - b * c;
    if !det.is_finite() || det.abs() < 1e-8 {
        return None;
    }
    Some(AffineTransform::from_matrix([
        d / det,
        -b / det,
        -c / det,
        a / det,
        (c * f - d * e) / det,
        (b * e - a * f) / det,
    ]))
}
