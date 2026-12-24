//! The viewport, media and font environment, and the nodes that follow it.

use super::*;

impl UiWorld {
    pub fn uses_viewport_basis(&self) -> bool {
        self.invalidation.viewport_basis_nodes != 0
    }

    pub fn viewport_basis_ids(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.invalidation
            .viewport_basis
            .values()
            .flat_map(|ids| ids.iter().copied())
    }

    /// Mounted viewport-dependent nodes in one document, without scanning other documents.
    /// Declares that `id` accepts drops, replacing any previous declaration.
    pub(crate) fn set_drop_target(&mut self, id: StableNodeId, accepts: nana_ui_core::DropAccepts) {
        self.overlays_a11y.drop_targets.insert(id, accepts);
    }

    /// Stops `id` accepting drops. Returns whether it was a target.
    pub(crate) fn clear_drop_target(&mut self, id: StableNodeId) -> bool {
        self.overlays_a11y.drop_targets.remove(&id).is_some()
    }

    /// Every node currently registered as a drop target.
    pub(crate) fn drop_target_ids(&self) -> impl Iterator<Item = StableNodeId> + '_ {
        self.overlays_a11y.drop_targets.keys().copied()
    }

    pub(crate) fn drop_target(&self, id: StableNodeId) -> Option<&nana_ui_core::DropAccepts> {
        self.overlays_a11y.drop_targets.get(&id)
    }

    pub(crate) fn drop_hover(&self) -> Option<(StableNodeId, nana_ui_core::DropEffect)> {
        self.overlays_a11y.drop_hover
    }

    pub(crate) fn set_drop_hover(
        &mut self,
        hover: Option<(StableNodeId, nana_ui_core::DropEffect)>,
    ) -> bool {
        if self.overlays_a11y.drop_hover == hover {
            return false;
        }
        if let Some((id, _)) = self.overlays_a11y.drop_hover {
            self.mark(id, DirtyMask::RENDER);
        }
        if let Some((id, _)) = hover {
            self.mark(id, DirtyMask::RENDER);
        }
        self.overlays_a11y.drop_hover = hover;
        true
    }

    /// Records the viewport a document was laid out against.
    pub(crate) fn set_document_viewport(
        &mut self,
        document: DocumentId,
        viewport: crate::LayoutViewport,
    ) {
        let previous = self
            .invalidation
            .document_viewports
            .insert(document, viewport);
        if previous != Some(viewport) && self.uses_viewport_basis() {
            // Where a sticky box stands follows its insets and margins, and
            // no layout of its own says that they moved.
            let sticky: Vec<_> = self
                .viewport_basis_ids_for(document)
                .filter(|&id| self.sticky_reads_viewport(id))
                .collect();
            for id in sticky {
                self.mark(
                    id,
                    DirtyMask::RENDER | DirtyMask::INPUT | DirtyMask::ACCESSIBILITY,
                );
            }
        }
        if previous != Some(viewport)
            && (self.uses_viewport_basis() || !self.motion.sized_runs.is_empty())
        {
            self.follow_viewport_transforms(document);
        }
        if previous != Some(viewport) && self.nodes.has_text_inputs() {
            let overlays: Vec<_> = self
                .nodes
                .text_overlay_nodes()
                .filter(|&id| self.document_of(id) == Some(document))
                .collect();
            for id in overlays {
                self.mark(id, DirtyMask::RENDER);
            }
        }
        self.set_media_viewport(viewport.width, viewport.height);
    }

    /// Current live `@media` evaluation environment on this world.
    pub fn media_env(&self) -> nana_ui_core::MediaEnv {
        self.invalidation.media_env
    }

    /// Replace the live `@media` evaluation environment. Returns `true` if
    /// any field changed.
    pub fn set_media_env(&mut self, env: nana_ui_core::MediaEnv) -> bool {
        if self.invalidation.media_env == env {
            return false;
        }
        self.invalidation.media_env = env;
        true
    }

    /// Update the logical viewport dimensions carried by [`Self::media_env`].
    /// Non-finite or non-positive values are ignored. Returns `true` if either
    /// dimension changed.
    pub fn set_media_viewport(&mut self, width: f32, height: f32) -> bool {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return false;
        }
        let env = &mut self.invalidation.media_env;
        if env.width.to_bits() == width.to_bits() && env.height.to_bits() == height.to_bits() {
            return false;
        }
        env.width = width;
        env.height = height;
        true
    }

    /// Update the display scale factor (`resolution_dppx`) carried by
    /// [`Self::media_env`]. Non-finite or non-positive values are ignored.
    /// Returns `true` if the value changed.
    pub fn set_scale_factor(&mut self, scale_factor: f32) -> bool {
        if !scale_factor.is_finite() || scale_factor <= 0.0 {
            return false;
        }
        let env = &mut self.invalidation.media_env;
        if env.resolution_dppx.to_bits() == scale_factor.to_bits() {
            return false;
        }
        env.resolution_dppx = scale_factor;
        true
    }

    /// Register `@font-face` rules on this world for host ingestion.
    ///
    /// Invalid rules (empty family or empty source list) and rules already
    /// registered on this world are ignored. Returns the number of newly
    /// queued rules.
    pub fn register_font_faces(&mut self, rules: &[nana_ui_core::FontFaceRule]) -> usize {
        let mut added = 0usize;
        for rule in rules {
            if !rule.is_valid() {
                continue;
            }
            if self
                .invalidation
                .registered_font_face_set
                .insert(rule.clone())
            {
                self.invalidation.registered_font_faces.push(rule.clone());
                self.invalidation.pending_font_faces.push(rule.clone());
                added += 1;
            }
        }
        added
    }

    /// Whether newly registered `@font-face` rules are waiting for host
    /// ingestion.
    #[inline]
    pub fn has_pending_font_faces(&self) -> bool {
        !self.invalidation.pending_font_faces.is_empty()
    }

    /// Drain newly registered `@font-face` rules waiting for host ingestion.
    pub fn take_pending_font_faces(&mut self) -> Vec<nana_ui_core::FontFaceRule> {
        if self.invalidation.pending_font_faces.is_empty() {
            return Vec::new();
        }
        std::mem::take(&mut self.invalidation.pending_font_faces)
    }

    /// All deduplicated `@font-face` rules registered on this world, in
    /// registration order.
    pub fn registered_font_faces(&self) -> &[nana_ui_core::FontFaceRule] {
        &self.invalidation.registered_font_faces
    }

    /// Viewport `document` was last laid out against.
    pub(crate) fn document_viewport(&self, document: DocumentId) -> Option<crate::LayoutViewport> {
        self.invalidation.document_viewports.get(&document).copied()
    }

    /// What a viewport resize of `document` from `previous` to `viewport`
    /// seeds. Each root: the constraint it hands its children moved on the
    /// axes the viewport did, so only the children that consume those axes
    /// lay out again. Each box that resolves against a side of the viewport
    /// that moved: its own size may move on either axis, as a sizing write
    /// would. A `vw` box is not seeded by a height-only resize. With no
    /// previous viewport, the whole document.
    pub(crate) fn viewport_resize_seeds(
        &self,
        document: DocumentId,
        previous: Option<crate::LayoutViewport>,
        viewport: crate::LayoutViewport,
    ) -> Vec<crate::LayoutFrontierSeed> {
        let roots = self.document_roots(document);
        let Some(previous) = previous else {
            return roots
                .into_iter()
                .chain(self.viewport_basis_ids_for(document))
                .map(crate::LayoutFrontierSeed::layout)
                .collect();
        };
        let inline = previous.width.to_bits() != viewport.width.to_bits();
        let block = previous.height.to_bits() != viewport.height.to_bits();
        if !inline && !block {
            return Vec::new();
        }
        let mut axes = LayoutDependencyFootprint::NONE;
        if inline {
            axes = axes.union(LayoutDependencyFootprint::CONSUMES_PARENT_INLINE_CONSTRAINT);
        }
        if block {
            axes = axes.union(LayoutDependencyFootprint::CONSUMES_PARENT_BLOCK_CONSTRAINT);
        }
        let root = LayoutInvalidation::new(
            LayoutInvalidationSource::Viewport,
            InvalidationReason::VIEWPORT,
            InvalidationKind::MEASURE.union(InvalidationKind::PLACEMENT),
            LayoutStyleChange::SIZING,
            axes,
        );
        let basis = LayoutInvalidation {
            source: LayoutInvalidationSource::Viewport,
            reason: InvalidationReason::VIEWPORT,
            ..layout_style_invalidation(
                nana_ui_core::LayoutStyleChange::SIZING_BOTH
                    .union(nana_ui_core::LayoutStyleChange::POSITION),
                false,
                None,
            )
        };
        let moved = nana_ui_core::ViewportAxes {
            width: inline,
            height: block,
        };
        roots
            .into_iter()
            .map(|id| crate::LayoutFrontierSeed::new(id, root))
            .chain(
                self.viewport_basis_ids_for(document)
                    .filter(|id| {
                        self.nodes.get(*id).is_some_and(|record| {
                            record.resolved_layout.viewport_axes().intersects(moved)
                        })
                    })
                    .map(|id| crate::LayoutFrontierSeed::new(id, basis)),
            )
            .collect()
    }

    /// Forgets a document's viewport once it holds no roots.
    pub(crate) fn clear_document_viewport(&mut self, document: DocumentId) {
        self.invalidation.document_viewports.remove(&document);
    }

    /// Viewport of the document owning `id`, if it has been laid out.
    pub(crate) fn document_viewport_of(&self, id: StableNodeId) -> Option<crate::LayoutViewport> {
        if self.invalidation.geometry_frame.get().is_some() {
            self.invalidation.geometry_read_page.set(true);
        }
        let document = self.node(id)?.document;
        self.invalidation.document_viewports.get(&document).copied()
    }

    /// The viewport's sides as the `vw` / `vh` paddings, margins and insets
    /// of `style`, `id`'s own, resolve against them; `None` for a style that
    /// has none, whose edges then do not depend on the viewport.
    pub fn edge_viewport_for(
        &self,
        id: StableNodeId,
        style: &nana_ui_core::LayoutStyle,
    ) -> Option<(f32, f32)> {
        if !style.edge_viewport_axes().any() {
            return None;
        }
        self.document_viewport_of(id)?.lengths()
    }

    /// The viewport's sides as `vw` / `vh` in the `transform` of `style`,
    /// `id`'s own, resolve against them; `None` for one that has none.
    pub(crate) fn transform_viewport_for(
        &self,
        id: StableNodeId,
        style: &nana_ui_core::LayoutStyle,
    ) -> Option<(f32, f32)> {
        if !style.transform_viewport_axes().any() {
            return None;
        }
        self.document_viewport_of(id)?.lengths()
    }

    pub fn viewport_basis_ids_for(
        &self,
        document: DocumentId,
    ) -> impl Iterator<Item = StableNodeId> + '_ {
        self.invalidation
            .viewport_basis
            .get(&document)
            .into_iter()
            .flat_map(|ids| ids.iter().copied())
    }
}
