//! Compositor layer inspection, readouts, work counters, and scheduling queries.

use super::*;
use crate::scene;

impl UiScene {
    pub fn compositor_layer(&self, node: StableNodeId) -> Option<&CompositorLayer> {
        self.compositor.layer(node)
    }

    pub fn compositor_layers(&self) -> impl Iterator<Item = &CompositorLayer> {
        self.compositor.layers.values()
    }

    pub fn compositor_layer_count(&self) -> usize {
        self.compositor.layers.len()
    }

    pub fn compositor_work_counters(&self) -> MotionWorkCounters {
        MotionWorkCounters {
            compositor_layers_active: self.compositor.layers.len(),
            compositor_layers_promoted: self.compositor.last_promoted,
            compositor_layers_demoted: self.compositor.last_demoted,
            compositor_cache_bytes: 0,
            ..MotionWorkCounters::default()
        }
    }

    /// Fill layer / promotion / GPU-evaluator fields on Runtime inspector rows.
    pub fn annotate_motion_inspector(&self, entries: &mut [MotionInspectorEntry]) {
        for entry in entries {
            let Some(node) = StableNodeId::new(entry.node) else {
                continue;
            };
            if let Some(layer) = self.compositor.layer(node) {
                entry.layer = Some(layer.id.get());
                entry.layer_promotion_reason = Some(match layer.kind {
                    CompositorLayerKind::TransformOpacity => "transform/opacity presentation",
                    CompositorLayerKind::FilterClip => "clip/effect presentation",
                });
                if self.compositor.requested.contains(&node) && layer.bindings.is_empty() {
                    entry.layer_promotion_reason = Some("explicit request_compositor_layer");
                }
                if entry.evaluator == nana_ui_core::motion::MotionEvaluatorBackend::Gpu {
                    let ids = self.compositor_gpu_motion_ids(node);
                    if ids == (0, 0) {
                        entry.evaluator = nana_ui_core::motion::MotionEvaluatorBackend::Cpu;
                        if entry.cpu_fallback_reason.is_none() {
                            entry.cpu_fallback_reason = Some(
                                "CPU SceneDraw: primitive kind does not evaluate compositor motion on GPU."
                                    .to_string(),
                            );
                        }
                    }
                }
            } else if matches!(
                self.compositor.phases.get(&node),
                Some(LayerPhase::PendingPromote { .. })
            ) {
                entry.layer_promotion_reason = Some("pending promote hysteresis (16ms)");
            }
        }
    }

    /// Whether the compositor has anything left to show at a later clock:
    /// motion still running, a promotion or demotion waiting out its hold,
    /// or live glyph and chart presentation. Layers whose motion has all
    /// finished (a fade that holds its end value) or is paused keep their
    /// layer but stop driving frames.
    pub fn compositor_needs_tick(&self) -> bool {
        self.compositor.motion_live
            || self.compositor.phases.values().any(|phase| {
                matches!(
                    phase,
                    LayerPhase::PendingPromote { .. } | LayerPhase::PendingDemote { .. }
                )
            })
            || !self.compositor.pending.is_empty()
            || self.glyph_presentation_live()
            || self.gpu_payload_live()
    }

    /// Whether [`Self::apply_presentation`] can observe any new state on this
    /// scene at `now`.
    ///
    /// Idle, hidden, paused, and finished-holding compositor tracks that have
    /// already settled on the scene return `false`, letting
    /// `RuntimeDocument::flush` skip `Arc::make_mut(&mut self.scene)`.
    pub fn compositor_needs_presentation(
        &self,
        store: &PresentationStore,
        now: Duration,
        descriptors: Option<&MotionDescriptorStore>,
    ) -> bool {
        if self.compositor_needs_tick() {
            return true;
        }
        if self
            .glyph_live
            .values()
            .any(|until| until.is_none_or(|until| until > now))
            || self.gpu_payload_live.values().any(|until| *until > now)
        {
            return true;
        }
        let has_compositor_state = self.compositor.has_presentation()
            || !self.compositor.phases.is_empty()
            || !self.compositor.requested.is_empty()
            || !self.nodes.opacity_motion.is_empty()
            || !self.nodes.filter_motion.is_empty()
            || store.has_class(AnimationClass::Compositor);
        if now < self.compositor.gpu.now
            && (has_compositor_state
                || !self.glyph_live.is_empty()
                || !self.gpu_payload_live.is_empty()
                || !self.glyph_objects.is_empty()
                || descriptors.is_some_and(|descriptors| descriptors.slot_capacity() > 0))
        {
            return true;
        }
        if has_compositor_state
            && descriptors.is_some_and(|descriptors| {
                self.compositor.gpu.source != descriptors.source()
                    || self.compositor.gpu.structure_epoch != descriptors.structure_epoch()
                    || self.compositor.gpu.slot_capacity != descriptors.slot_capacity()
            })
        {
            return true;
        }
        if !self.glyph_objects.is_empty() && self.compositor.last_store_revision.is_none() {
            return true;
        }
        if self.compositor.last_store_revision == Some(store.compositor_revision()) {
            return false;
        }
        !self.compositor.requested.is_empty()
            || !self.compositor.layers.is_empty()
            || !self.compositor.phases.is_empty()
            || !self.nodes.opacity_motion.is_empty()
            || !self.nodes.filter_motion.is_empty()
            || store.overlays().any(|overlay| {
                overlay.track.property.animation_class() == AnimationClass::Compositor
                    && StableNodeId::new(overlay.track.target.get())
                        .is_some_and(|node| self.nodes.contains_key(&node))
            })
    }

    pub(in crate::scene) fn compositor_now(&self) -> Duration {
        self.compositor.gpu.now
    }

    pub fn compositor_layer_requested(&self, node: StableNodeId) -> bool {
        self.compositor.requested.contains(&node)
    }

    /// Where presentation last restarted, for the tests of this crate that
    /// say when it does.
    #[cfg(test)]
    pub(crate) fn presentation_revision(&self) -> u64 {
        self.last_change_of(scene::change::ChangeSet::PRESENTED)
    }

    pub fn surface_generation(&self) -> u64 {
        self.compositor.surface_generation
    }

    pub fn motion_gpu_now(&self) -> Duration {
        self.compositor.gpu.now
    }

    pub fn motion_gpu_structure_epoch(&self) -> u64 {
        self.compositor.gpu.structure_epoch
    }

    /// Descriptor store the packed table came from; see
    /// `MotionDescriptorStore::source`.
    pub fn motion_gpu_source(&self) -> u64 {
        self.compositor.gpu.source
    }

    pub fn motion_gpu_descriptors(&self) -> &[MotionGpuDescriptor] {
        &self.compositor.gpu.descriptors
    }

    /// Whether any compositor motion is advancing or any promoted layer still
    /// carries an active GPU motion descriptor binding.
    pub fn compositor_gpu_motion_active(&self) -> bool {
        self.compositor.motion_live
            || self.compositor.layers.values().any(|layer| {
                layer.bindings.iter().any(|binding| {
                    binding.generation != 0
                        && self
                            .compositor
                            .gpu
                            .descriptors
                            .get(binding.index as usize)
                            .is_some_and(|desc| {
                                desc.generation == binding.generation && desc.is_live()
                            })
                })
            })
    }

    pub fn motion_gpu_keyframes(&self) -> &[MotionGpuKeyframe] {
        &self.compositor.gpu.keyframes
    }

    /// Advanced request: promote `node` once hysteresis allows, even without overlay.
    ///
    /// The framework makes no such request itself. A caller reaches it
    /// here, or through a record whose `compositor.request_layer` is set,
    /// which is what the Runtime extracts for a node asked for with
    /// `UiWorld::request_compositor_layer`: a consumer that holds a
    /// `UiWorld` directly makes the same request either way.
    ///
    /// A layer presents the transform its box had at the last
    /// [`Self::apply_presentation`]. A delta that gives the box another
    /// style transform leaves a requested layer on the old one until the
    /// next presentation, so present in the frame that applies the delta.
    ///
    /// One thing is drawn by the difference. A surface that floats draws
    /// the fixed boxes it holds through the transform presented for it
    /// where that is not its style's, whichever presents it: a track, a
    /// layer waiting out its hold, or a requested layer. So from the
    /// delta that writes such a surface another style transform to the
    /// next presentation, those boxes are drawn through what was
    /// presented last: the scene culls them where they are drawn, and
    /// reports the page as that delta's damage. Under a requested layer
    /// the presentation puts them back under the style's transform; under
    /// a track they follow the track.
    pub fn request_compositor_layer(&mut self, node: StableNodeId) {
        if self.compositor.requested.insert(node) {
            self.compositor.last_store_revision = None;
        }
    }

    pub fn clear_compositor_layer_request(&mut self, node: StableNodeId) {
        if self.compositor.requested.remove(&node) {
            self.compositor.last_store_revision = None;
        }
    }

    /// Host hook after surface/device generation changes. Layers record the new
    /// generation so GPU resources can be rebuilt; this does not extract.
    /// The document's frame interval (`presentation_frame_interval`): an
    /// open shutter exposes a fraction of it (Issue #323). Hosts set it
    /// before [`Self::apply_presentation`]; it defaults to 16 ms.
    pub fn set_presentation_frame_interval(&mut self, interval: Duration) {
        self.presentation_frame_interval = interval;
    }

    pub fn set_surface_generation(&mut self, generation: u64) {
        if self.compositor.surface_generation == generation {
            return;
        }
        self.compositor.surface_generation = generation;
        for layer in self.compositor.layers.values_mut() {
            layer.surface_generation = generation;
        }
        self.presentation_changed(scene::change::ChangeSet::SURFACE);
    }
}
