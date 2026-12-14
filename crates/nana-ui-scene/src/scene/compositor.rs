//! Compositor layers: presentation transform/opacity over retained primitives.
//!
//! [`OpacityGroup`] / [`FilterGroup`] stay dest-isolation groups. They are not
//! renamed into this type. Layout-class properties (width/height) never promote.

use std::sync::Arc;
use std::time::Duration;

use nana_ui_core::motion::{
    AnimatableProperty, AnimationClass, AnimationPlayState, AnimationPlayback, ClipRectValue,
    MOTION_GPU_KIND_CLIP, MotionCurve, MotionDescriptorStore, MotionGpuDescriptor,
    MotionGpuKeyframe, MotionHandle, MotionInspectorEntry, MotionSample, MotionTargetId,
    MotionTrack, MotionTrackId, MotionValue, MotionWorkCounters, PresentationStore, evaluate_track,
};
use nana_ui_core::{ColorFilter, PaintTransform};
use nana_ui_runtime::scene_contract::ExtractedNode;
use nana_ui_runtime::{NodeMap, NodeSet, StableNodeId};

use super::{AffineTransform, KeptNode, UiScene, local_opacity, node_scene_transform};

/// Candidate must stay compositor-eligible this long before a layer is created.
/// Sub-frame overlay flashes never promote.
pub const LAYER_PROMOTE_HOLD: Duration = Duration::from_millis(16);
/// After becoming ineligible, the layer stays for this long so brief overlay
/// gaps (hover flicker) reuse the same identity instead of demote/promote.
pub const LAYER_DEMOTE_HOLD: Duration = Duration::from_millis(120);

const COMPOSITOR_PROPERTIES: [AnimatableProperty; 5] = [
    AnimatableProperty::Transform,
    AnimatableProperty::Opacity,
    AnimatableProperty::Clip,
    AnimatableProperty::ShaderParameter,
    AnimatableProperty::Filter,
];

/// Stable layer identity. Equals the promoting node's [`StableNodeId`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CompositorLayerId(u64);

impl CompositorLayerId {
    pub fn from_node(node: StableNodeId) -> Self {
        Self(node.get())
    }

    pub const fn get(self) -> u64 {
        self.0
    }

    pub fn node(self) -> Option<StableNodeId> {
        StableNodeId::new(self.0)
    }
}

/// Compact Motion IR binding on a layer. `index`/`generation` are Workstream
/// D's [`MotionHandle`]; `generation == 0` means no live descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CompositorMotionBinding {
    pub track_id: MotionTrackId,
    pub index: u32,
    pub generation: u32,
}

impl CompositorMotionBinding {
    pub fn from_track(
        track_id: MotionTrackId,
        descriptors: Option<&MotionDescriptorStore>,
    ) -> Self {
        let handle = descriptors
            .and_then(|store| store.handle_for(track_id))
            .unwrap_or(MotionHandle::NULL);
        Self {
            track_id,
            index: handle.index(),
            generation: handle.generation(),
        }
    }

    pub fn handle(self) -> MotionHandle {
        MotionHandle::from_parts(self.index, self.generation)
    }
}

/// Per-primitive compositor encode. GPU ids are only valid for kinds that
/// evaluate in shader; others keep CPU [`SceneDraw`] presentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompositorPaintEncode {
    pub transform: AffineTransform,
    /// Scene-space pivot of the GPU transform overlay: the node's resolved
    /// `transform-origin`. Meaningless without a transform id.
    pub transform_origin: [f32; 2],
    pub opacity: f32,
    pub motion_ids: (u32, u32),
    /// Non-zero GPU descriptor id for `MOTION_GPU_KIND_CLIP` vertex bounds
    /// morphing (`0` when absent or running on CPU fallback before promotion).
    pub bounds_motion_id: u32,
    /// Pre-promotion CPU fallback bounds/radii sample when an active
    /// `ClipRectValue` track has not yet promoted onto the GPU slab.
    pub clip_bounds: Option<ClipRectValue>,
}

/// Why this subtree is a compositor layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositorLayerKind {
    /// Transform and/or opacity presentation.
    TransformOpacity,
    /// Clip and/or effect contract. Filter evaluation is not a dest `FilterGroup`.
    FilterClip,
}

/// Retained subtree plus presentation transform/opacity. Primitives stay in
/// logical geometry; the painter CPU-applies [`Self::transform`] / [`Self::opacity`].
#[derive(Debug, Clone, PartialEq)]
pub struct CompositorLayer {
    pub id: CompositorLayerId,
    pub node: StableNodeId,
    pub kind: CompositorLayerKind,
    pub transform: AffineTransform,
    pub opacity: f32,
    pub clip: Option<ClipRectValue>,
    pub effect: Option<ColorFilter>,
    /// An open shutter's streak on the page, in logical pixels (Issue #323);
    /// `None` while the shutter is closed or no transform track applies.
    pub motion_streak: Option<[f32; 2]>,
    pub bindings: Vec<CompositorMotionBinding>,
    /// Last observed surface/device generation. Hosts call
    /// [`UiScene::set_surface_generation`] after device loss (Workstream H
    /// owns the real GPU rebuild).
    pub surface_generation: u64,
    pub z_index: i32,
}

#[derive(Debug, Clone)]
enum LayerPhase {
    PendingPromote { since: Duration },
    Active,
    PendingDemote { since: Duration },
}

#[derive(Debug, Clone, Default)]
pub(super) struct CompositorRegistry {
    layers: NodeMap<CompositorLayer>,
    // Promotion delays allocating a layer, never applying presentation. Keep
    // the same sampled projection on the CPU until the layer takes over.
    pending: NodeMap<LayerSnapshot>,
    phases: NodeMap<LayerPhase>,
    requested: NodeSet,
    /// Whether some compositor motion bound in the last
    /// [`UiScene::apply_presentation`] still changes with time. A track that
    /// has finished and holds its last value, or is paused, samples the same
    /// at every later clock, so its layer needs no further frames.
    motion_live: bool,
    /// Last `PresentationStore::compositor_revision()` observed by
    /// `apply_presentation`, invalidated when scene nodes or layer requests
    /// change.
    pub(super) last_store_revision: Option<u64>,
    surface_generation: u64,
    last_promoted: usize,
    last_demoted: usize,
    gpu: MotionGpuPack,
}

#[derive(Debug, Clone)]
struct MotionGpuPack {
    source: u64,
    structure_epoch: u64,
    slot_capacity: usize,
    now: Duration,
    descriptors: Vec<MotionGpuDescriptor>,
    keyframes: Vec<MotionGpuKeyframe>,
}

impl Default for MotionGpuPack {
    fn default() -> Self {
        Self {
            source: 0,
            structure_epoch: u64::MAX,
            slot_capacity: 0,
            now: Duration::ZERO,
            descriptors: vec![MotionGpuDescriptor::vacant(0)],
            keyframes: vec![MotionGpuKeyframe::dummy()],
        }
    }
}

impl CompositorRegistry {
    fn layer(&self, node: StableNodeId) -> Option<&CompositorLayer> {
        self.layers.get(&node)
    }

    pub(super) fn opacity(&self, node: StableNodeId) -> Option<f32> {
        self.layer(node)
            .map(|layer| layer.opacity)
            .or_else(|| self.pending.get(&node).map(|pending| pending.opacity))
    }

    /// The filter `node`'s group presents now, sampled at the document's
    /// `now` (Issue #312); `None` while no filter track applies to it.
    pub(super) fn effect(&self, node: StableNodeId) -> Option<ColorFilter> {
        self.layer(node)
            .map(|layer| layer.effect)
            .or_else(|| self.pending.get(&node).map(|pending| pending.effect))
            .flatten()
    }

    pub(super) fn clip(&self, node: StableNodeId) -> Option<ClipRectValue> {
        self.layer(node)
            .and_then(|layer| layer.clip)
            .or_else(|| self.pending.get(&node).and_then(|pending| pending.clip))
    }

    /// The streak an open shutter draws `node`'s group along now.
    pub(super) fn motion_streak(&self, node: StableNodeId) -> Option<[f32; 2]> {
        self.layer(node)
            .map(|layer| layer.motion_streak)
            .or_else(|| self.pending.get(&node).map(|pending| pending.motion_streak))
            .flatten()
    }

    /// Whether a presented filter needs a floating-point working target, as
    /// the same filter written in the style would.
    pub(super) fn presents_extended_filter(&self) -> bool {
        self.layers
            .values()
            .filter_map(|layer| layer.effect.as_ref())
            .chain(
                self.pending
                    .values()
                    .filter_map(|pending| pending.effect.as_ref()),
            )
            .any(super::kinds::color_filter_has_extended_color)
    }

    pub(super) fn transform(&self, node: StableNodeId) -> Option<AffineTransform> {
        self.layer(node)
            .map(|layer| layer.transform)
            .or_else(|| self.pending.get(&node).map(|pending| pending.transform))
    }

    pub(super) fn has_presentation(&self) -> bool {
        !self.layers.is_empty() || !self.pending.is_empty()
    }

    /// Packs the store's descriptors again if it has others, and says
    /// whether a slot a layer is bound to then holds another descriptor
    /// for it ([`Self::pack_again`]).
    fn sync_gpu_pack(&mut self, store: &MotionDescriptorStore, now: Duration) -> bool {
        self.gpu.now = now;
        if self.gpu.source == store.source()
            && self.gpu.structure_epoch == store.structure_epoch()
            && self.gpu.slot_capacity == store.slot_capacity()
        {
            return false;
        }
        self.pack_again(store)
    }

    /// Whether a slot a layer is bound to holds another descriptor for it
    /// in the new pack: one of another property, or one that is live
    /// where the other was not. That is what
    /// [`UiScene::gpu_motion_id_for`] reads of the pack, binding by
    /// binding, so what was derived from it, the motion ids in the
    /// projection tables, is derived from another pack.
    ///
    /// A store that binds or frees a track gives its layer other bindings
    /// in the same frame, which says as much on its own; this is the store
    /// that puts another descriptor in a slot under the same track and
    /// generation.
    ///
    /// Out of line: a frame whose pack is the one held runs none of it.
    #[cold]
    #[inline(never)]
    fn pack_again(&mut self, store: &MotionDescriptorStore) -> bool {
        let (descriptors, keyframes) = store.pack_gpu();
        let read = |pack: &[MotionGpuDescriptor], binding: &CompositorMotionBinding| {
            pack.get(binding.index as usize)
                .filter(|descriptor| {
                    descriptor.generation == binding.generation && descriptor.is_live()
                })
                .map(|descriptor| descriptor.property)
        };
        let rebound = (self.layers.values())
            .flat_map(|layer| &layer.bindings)
            .filter(|binding| binding.generation != 0)
            .any(|binding| read(&self.gpu.descriptors, binding) != read(&descriptors, binding));
        self.gpu.source = store.source();
        self.gpu.structure_epoch = store.structure_epoch();
        self.gpu.slot_capacity = store.slot_capacity();
        self.gpu.descriptors = descriptors;
        self.gpu.keyframes = keyframes;
        rebound
    }
}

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

    pub(super) fn compositor_now(&self) -> Duration {
        self.compositor.gpu.now
    }

    pub fn compositor_layer_requested(&self, node: StableNodeId) -> bool {
        self.compositor.requested.contains(&node)
    }

    /// Where presentation last restarted: another value exactly when
    /// [`SceneChanges::PRESENTATION_RESTARTED`] happened, as it was before
    /// the reasons crossed the boundary. No longer a count of them.
    #[deprecated(
        note = "keep `change_stamp(SceneChanges::PRESENTATION_RESTARTED)` and compare it, or \
                ask `change_mark().changes_since(..)` for it"
    )]
    pub fn presentation_epoch(&self) -> u64 {
        self.last_change_of(super::change::ChangeSet::PRESENTED)
    }

    /// Where presentation last restarted, for the tests of this crate that
    /// say when it does.
    #[cfg(test)]
    pub(crate) fn presentation_revision(&self) -> u64 {
        self.last_change_of(super::change::ChangeSet::PRESENTED)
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
        self.presentation_changed(super::change::ChangeSet::SURFACE);
    }

    /// The boxes that fade their scroll edges and, as presented now, do
    /// nothing else, among the ones a presentation can change that of: those
    /// a motion composes as a group, those a layer presents, and those
    /// presented while a layer is pending. They are the ones whose groups
    /// the visibility index culls through
    /// ([`OpacityGroup::is_edge_fade_only`]).
    fn faded_groups_culled_through(&self) -> Vec<StableNodeId> {
        let mut culled: Vec<StableNodeId> = self
            .nodes
            .opacity_motion
            .iter()
            .chain(&self.nodes.filter_motion)
            .chain(self.compositor.layers.keys())
            .chain(self.compositor.pending.keys())
            .copied()
            .filter(|id| {
                self.nodes
                    .get(id)
                    .is_some_and(|node| super::groups::has_scroll_edge_fade(node))
                    && self
                        .own_opacity_group(*id)
                        .is_some_and(|group| group.is_edge_fade_only())
            })
            .collect();
        culled.sort_unstable();
        culled.dedup();
        culled
    }

    /// Bind compositor overlays from B's presentation store. Does not rebuild
    /// primitives on motion timestamp advance.
    ///
    /// A layer that moves does move the retained visibility index, though, and
    /// that is re-derived here: no extraction reaches this path, so nothing
    /// else will.
    pub fn apply_presentation(
        &mut self,
        store: &PresentationStore,
        now: Duration,
        descriptors: Option<&MotionDescriptorStore>,
    ) {
        let culled_before = self.faded_groups_culled_through();
        let before = self.compositor.gpu.now;
        let rebound = if let Some(store) = descriptors {
            self.compositor.sync_gpu_pack(store, now)
        } else {
            self.compositor.gpu.now = now;
            false
        };
        // Glyph and chart presentation is live only while the clock is short
        // of its end, and the frame that reaches the end is the one that
        // shows it finished. Nothing else of the scene changes on that frame,
        // so without a new epoch the painter would keep the frame before it:
        // the last glyph part-way through its fade, or, with no intro to
        // play, not yet shown at all.
        let ended = |until: Duration| before < until && until <= now;
        let rewound_live = now < before
            && (self
                .glyph_live
                .values()
                .any(|until| until.is_none_or(|until| until > now))
                || self.gpu_payload_live.values().any(|until| *until > now));
        if rewound_live
            || self
                .glyph_live
                .values()
                .any(|until| until.is_some_and(ended))
            || self.gpu_payload_live.values().any(|until| ended(*until))
        {
            self.presentation_changed(super::change::ChangeSet::EMPTY);
        }
        self.compositor.last_promoted = 0;
        self.compositor.last_demoted = 0;
        let mut candidates = self.compositor.requested.clone();
        for overlay in store.overlays() {
            if overlay.track.property.animation_class() != AnimationClass::Compositor {
                continue;
            }
            if let Some(node) = StableNodeId::new(overlay.track.target.get())
                && self.nodes.contains_key(&node)
            {
                candidates.insert(node);
            }
        }
        for node in self.compositor.layers.keys().copied() {
            candidates.insert(node);
        }
        for node in self.compositor.phases.keys().copied() {
            candidates.insert(node);
        }
        // Motion inside a subtree that generates no box (`hidden`,
        // `display: none`, a closed overlay branch) shows nothing at any later
        // clock, so it drives no frames, as a CSS animation under
        // `display: none` does not run. Showing the subtree extracts it again
        // and the motion drives frames from there.
        let shown = |node: &StableNodeId| {
            self.nodes
                .get(node)
                .filter(|extracted| extracted.style.box_visible)
        };
        let motion_live_before = self.compositor.motion_live;
        self.compositor.motion_live = store.overlays().any(|overlay| {
            overlay.track.property.animation_class() == AnimationClass::Compositor
                && StableNodeId::new(overlay.track.target.get())
                    .is_some_and(|node| shown(&node).is_some())
                && track_changes_after(&overlay.track, now)
        }) || descriptors.is_some_and(|descriptors| {
            candidates.iter().any(|node| {
                shown(node).is_some_and(|extracted| {
                    extracted.compositor.bindings.iter().any(|track| {
                        store.get(*track).is_none()
                            && descriptors.handle_for(*track).is_some_and(|handle| {
                                descriptors.get(handle).is_some_and(|desc| {
                                    desc.playback.play_state != AnimationPlayState::Paused
                                        && descriptors.evaluate(handle, now).is_some_and(|sample| {
                                            sample_changes_after(&sample, desc.curve, desc.playback)
                                        })
                                })
                            })
                    })
                })
            })
        });

        if candidates.is_empty()
            && self.nodes.opacity_motion.is_empty()
            && self.nodes.filter_motion.is_empty()
        {
            if motion_live_before != self.compositor.motion_live {
                self.presentation_restarted(super::change::ChangeSet::EMPTY);
            }
            self.present_inline_objects(now);
            self.compositor.last_store_revision = Some(store.compositor_revision());
            return;
        }

        let surface_generation = self.compositor.surface_generation;
        // A slot bound under the same track and generation that holds
        // another descriptor changes what is presented like any other
        // change of a layer: the tables that name the slots are dropped
        // below, and the change is published to whoever painted from it.
        let mut changed = motion_live_before != self.compositor.motion_live || rebound;
        let mut needs_bounds_refresh = false;
        let mut opacity_groups = NodeSet::default();
        let mut filter_groups = NodeSet::default();
        let extended_before = self.compositor.presents_extended_filter();

        for node in candidates {
            let Some(extracted) = self.nodes.get(&node) else {
                self.compositor.phases.remove(&node);
                if self.compositor.pending.remove(&node).is_some() {
                    changed = true;
                    needs_bounds_refresh = true;
                }
                if self.compositor.layers.remove(&node).is_some() {
                    self.compositor.last_demoted = self.compositor.last_demoted.saturating_add(1);
                    changed = true;
                }
                continue;
            };
            // The one read of the projection tables in this loop, and it
            // reads only where the node's box stands: a column made from the
            // records and from which placements are live. The loop writes
            // compositor state alone, so that column is current here though
            // the columns made from layers and motion are behind until the
            // drop below. A read of any other column from inside this loop
            // would see the frame before.
            let snapshot = layer_snapshot(
                extracted,
                self.placed_layout(extracted),
                store,
                now,
                self.presentation_frame_interval,
                descriptors,
            );
            if snapshot.has_opacity
                && (super::has_extracted_child(&self.nodes, extracted)
                    || extracted.custom_paint.is_some()
                    || extracted.widget_paint.is_some()
                    || self.node_primitive_count(node) > 1)
            {
                opacity_groups.insert(node);
            }
            // A presented filter always isolates its node, a leaf included:
            // the quad's own filter is baked at extraction, and the sample
            // reaches paint only as the group's uniform.
            if snapshot.effect.is_some() || snapshot.motion_streak.is_some() {
                filter_groups.insert(node);
            }
            let eligible = snapshot.eligible || self.compositor.requested.contains(&node);
            let previous = self.compositor.phases.get(&node).cloned();
            let waiting = eligible
                && match previous {
                    None => !hold_elapsed(
                        now,
                        snapshot.eligible_since.unwrap_or(now),
                        LAYER_PROMOTE_HOLD,
                    ),
                    Some(LayerPhase::PendingPromote { since }) => {
                        !hold_elapsed(now, since, LAYER_PROMOTE_HOLD)
                    }
                    _ => false,
                };
            if waiting {
                let old = self.compositor.pending.get(&node);
                changed |= old != Some(&snapshot);
                needs_bounds_refresh |= old.is_none_or(|old| {
                    old.transform != snapshot.transform || old.clip != snapshot.clip
                });
                self.compositor.pending.insert(node, snapshot.clone());
            } else if self.compositor.pending.remove(&node).is_some() {
                changed = true;
                needs_bounds_refresh = true;
            }
            // Demotion retains allocation, not a removed track's last sample.
            // Cancelling an opacity track must immediately restore base paint,
            // including while another property keeps this layer alive.
            let gpu_clip_id = self.gpu_clip_motion_id(node);
            if let Some(layer) = self.compositor.layers.get_mut(&node) {
                let bindings_changed = layer.bindings != snapshot.bindings;
                let clip_gpu_active = gpu_clip_id != 0
                    && !bindings_changed
                    && layer.clip.is_some() == snapshot.clip.is_some();
                let clip_cpu_changed = !clip_gpu_active && layer.clip != snapshot.clip;
                let projection_changed = layer.transform != snapshot.transform
                    || layer.kind != snapshot.kind
                    || layer.z_index != extracted.z_index
                    || clip_cpu_changed;
                // A filter sample, like an opacity sample, changes the
                // group's uniform: no geometry, layout or extraction.
                changed |= projection_changed
                    || layer.opacity != snapshot.opacity
                    || layer.effect != snapshot.effect
                    || layer.motion_streak != snapshot.motion_streak
                    || bindings_changed;
                needs_bounds_refresh |= projection_changed || bindings_changed;
                layer.transform = snapshot.transform;
                layer.opacity = snapshot.opacity;
                layer.clip = snapshot.clip;
                layer.kind = snapshot.kind;
                layer.bindings.clone_from(&snapshot.bindings);
                layer.effect = snapshot.effect;
                layer.motion_streak = snapshot.motion_streak;
                layer.z_index = extracted.z_index;
            }
            match (eligible, previous) {
                (true, None) => {
                    let since = snapshot.eligible_since.unwrap_or(now);
                    if hold_elapsed(now, since, LAYER_PROMOTE_HOLD) {
                        let z_index = extracted.z_index;
                        self.compositor.layers.insert(
                            node,
                            make_layer(extracted.id, z_index, snapshot, surface_generation),
                        );
                        self.compositor.phases.insert(node, LayerPhase::Active);
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    } else {
                        self.compositor
                            .phases
                            .insert(node, LayerPhase::PendingPromote { since });
                    }
                }
                (true, Some(LayerPhase::PendingPromote { since })) => {
                    if hold_elapsed(now, since, LAYER_PROMOTE_HOLD) {
                        let z_index = extracted.z_index;
                        self.compositor.layers.insert(
                            node,
                            make_layer(extracted.id, z_index, snapshot, surface_generation),
                        );
                        self.compositor.phases.insert(node, LayerPhase::Active);
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    } else {
                        self.compositor
                            .phases
                            .insert(node, LayerPhase::PendingPromote { since });
                    }
                }
                (true, Some(LayerPhase::Active) | Some(LayerPhase::PendingDemote { .. })) => {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        self.compositor.layers.entry(node)
                    {
                        let z_index = extracted.z_index;
                        entry.insert(make_layer(
                            extracted.id,
                            z_index,
                            snapshot,
                            surface_generation,
                        ));
                        self.compositor.last_promoted =
                            self.compositor.last_promoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    }
                    self.compositor.phases.insert(node, LayerPhase::Active);
                }
                (false, Some(LayerPhase::Active)) => {
                    self.compositor
                        .phases
                        .insert(node, LayerPhase::PendingDemote { since: now });
                }
                (false, Some(LayerPhase::PendingDemote { since })) => {
                    if hold_elapsed(now, since, LAYER_DEMOTE_HOLD) {
                        self.compositor.layers.remove(&node);
                        self.compositor.phases.remove(&node);
                        self.compositor.last_demoted =
                            self.compositor.last_demoted.saturating_add(1);
                        changed = true;
                        needs_bounds_refresh = true;
                    }
                }
                (false, Some(LayerPhase::PendingPromote { .. }) | None) => {
                    self.compositor.phases.remove(&node);
                }
            }
        }

        // Only a change of isolation membership rebuilds retained projection.
        // Sampling opacity (including pending promotion and terminal holds)
        // changes group uniforms, not geometry, layout, or Runtime extraction.
        let changed_groups: Vec<_> = self
            .nodes
            .opacity_motion
            .symmetric_difference(&opacity_groups)
            .chain(
                self.nodes
                    .filter_motion
                    .symmetric_difference(&filter_groups),
            )
            .copied()
            .collect();
        let mut carried = self.take_derived().unwrap_or_default();
        #[cfg(test)]
        let entered = super::derived_counts::Entered::of(
            super::derived_counts::Pass::Presentation,
            &carried,
            self.change_revision(),
        );
        let groups_changed = !changed_groups.is_empty();
        if groups_changed {
            self.nodes.opacity_motion = opacity_groups;
            self.nodes.filter_motion = filter_groups;
            let mut rebuild = NodeSet::default();
            let mut pending = changed_groups;
            while let Some(id) = pending.pop() {
                if rebuild.insert(id)
                    && let Some(node) = self.nodes.get(&id)
                {
                    pending.extend(node.children.iter().copied());
                }
            }
            self.rebuild_scratch.begin();
            let mut changes = super::DeltaChanges::default();
            for id in rebuild {
                self.rebuild_node_primitives(id, &mut changes);
            }
            self.rebuild_scratch.end();
            self.sort_primitives();
            carried.frame_plan = None;
            changed = true;
        }
        // After the rebuild, which builds an inline object where the text
        // lays it out: presented before, an object under a group that forms
        // or dissolves this frame would show there, unpresented, until the
        // next one.
        self.present_inline_objects(now);

        debug_assert!(
            changed || !needs_bounds_refresh,
            "bounds are refreshed for a layer that moved, and the tables that place it are kept"
        );
        if changed {
            self.presented_projection_changed(&mut carried);
        }
        if extended_before != self.compositor.presents_extended_filter() {
            carried.extended_color = None;
        }
        if groups_changed {
            if carried.visibility.take().is_some() {
                if let Ok(plan) = self.compile_frame_plan() {
                    let ext = carried.extended_color;
                    self.store_derived(super::derived::SceneDerived {
                        projection: None,
                        frame_plan: Some(Arc::clone(&plan)),
                        visibility: None,
                        extended_color: ext,
                    });
                    let _ = self.derived_projection();
                    let vis = Arc::new(super::VisibilityIndex::new(self, plan));
                    self.set_derived_visibility(vis);
                } else {
                    self.store_derived(carried);
                }
            } else {
                self.store_derived(carried);
            }
        } else if needs_bounds_refresh
            || (self.compositor_projection_dirty && self.compositor.has_presentation())
            // What a group that fades its scroll edges holds is culled only
            // while the fade is all the group does. A sample can end that,
            // or bring it back, with the same groups as before: the bounds
            // are the index's to say again.
            || culled_before != self.faded_groups_culled_through()
        {
            // Opacity-only compositor frames keep the visibility index hot;
            // projection or topology changes re-derive its retained bounds.
            if let Some(mut visibility) = carried.visibility.take() {
                // The tables are stored back as they are. A frame that
                // refreshes bounds because a layer, a pending promotion or
                // a binding moved has `changed`, and set them aside above;
                // one that comes only because a delta left the
                // compositor's projection dirty has written nothing they
                // read here, and holds the ones the delta's row left.
                self.store_derived(carried);
                Arc::make_mut(&mut visibility).refresh_bounds(self);
                self.set_derived_visibility(visibility);
            } else {
                self.store_derived(carried);
            }
        } else {
            self.store_derived(carried);
        }
        self.compositor.last_store_revision = Some(store.compositor_revision());
        self.compositor_projection_dirty = false;
        #[cfg(test)]
        entered.left(self);
        #[cfg(debug_assertions)]
        self.audit_retained_projection();
    }

    /// What a layer, a pending promotion or an isolation group presents
    /// moved what the nodes under it inherit, with no extraction: their
    /// transform, their opacity, the group they draw into.
    ///
    /// It is published as its own reason beside the restart of
    /// presentation, so an answer derived from the scene's projection
    /// ([`SceneChanges::PROJECTION`]) is derived again, and the projection
    /// tables `carried` holds are set aside here: no key voids them.
    fn presented_projection_changed(&mut self, carried: &mut super::derived::SceneDerived) {
        self.presentation_changed(super::change::ChangeSet::PRESENTED_PROJECTION);
        carried.projection = None;
    }

    pub(super) fn forget_compositor_node(&mut self, id: StableNodeId) {
        self.nodes.opacity_motion.remove(&id);
        self.nodes.filter_motion.remove(&id);
        if let Ok(reported) = self.filter_depth_reported.get_mut()
            && !reported.is_empty()
        {
            reported.remove(&id);
        }
        self.compositor.layers.remove(&id);
        self.compositor.pending.remove(&id);
        self.compositor.phases.remove(&id);
        self.compositor.requested.remove(&id);
    }

    pub(super) fn retain_compositor_requests(&mut self, node: &ExtractedNode) {
        if node.compositor.request_layer {
            self.compositor.requested.insert(node.id);
        } else {
            self.compositor.requested.remove(&node.id);
        }
    }

    pub(super) fn resolved_local_transform_at(
        &self,
        node: &KeptNode,
        placed_origin: [f32; 2],
        block_3d: bool,
        parent_perspective: Option<nana_ui_core::ParentPerspective>,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> AffineTransform {
        let placed = nana_ui_runtime::LayoutBox {
            x: placed_origin[0],
            y: placed_origin[1],
            ..node.layout
        };
        self.resolved_page_transform_at(node, placed, block_3d, parent_perspective, precomputed)
    }

    pub(super) fn resolved_page_transform_at(
        &self,
        node: &KeptNode,
        placed: nana_ui_runtime::LayoutBox,
        block_3d: bool,
        parent_perspective: Option<nana_ui_core::ParentPerspective>,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> AffineTransform {
        // A closed 3D context refuses this node's transform, and a layer does
        // not reopen it. `layer_snapshot` cannot see the rule — it is handed
        // one node, and the answer is about the ancestors above it — so the
        // refusal is made here too, or promoting a layer (an opacity fade is
        // enough) hands back the projection the ancestor walk denied.
        if block_3d && node.source_style.layout.transforms.transform_3d.is_some() {
            return self.with_sticky_translation_at(
                node,
                placed,
                AffineTransform::IDENTITY,
                precomputed,
            );
        }
        // A triggered menu's presentation moves its hanging surface, not its
        // trigger: see `hanging_transform`.
        let transform = self
            .compositor
            .transform(node.id)
            .filter(|_| !super::SceneTraits::has(node, super::SceneTraits::SPLITS_CHILDREN))
            .unwrap_or_else(|| {
                node_scene_transform(
                    node.source_style.layout.as_ref(),
                    placed,
                    block_3d,
                    parent_perspective,
                )
            });
        self.with_sticky_translation_at(node, placed, transform, precomputed)
    }

    pub(super) fn hanging_transform_with(
        &self,
        menu: StableNodeId,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> Option<AffineTransform> {
        let node = self
            .nodes
            .get(&menu)
            .filter(|node| super::SceneTraits::has(node, super::SceneTraits::SPLITS_CHILDREN))?;
        let presented = self.compositor.transform(menu)?;
        let placed = match precomputed {
            Some((idx_map, origins)) if self.placement_live => {
                let [x, y] = idx_map
                    .get(&menu)
                    .map_or([node.layout.x, node.layout.y], |&i| origins[i]);
                nana_ui_runtime::LayoutBox {
                    x,
                    y,
                    ..node.layout
                }
            }
            _ if !self.placement_live => node.layout,
            _ => {
                let [x, y] = super::placement::placed_origin_uncached(&self.nodes, node);
                nana_ui_runtime::LayoutBox {
                    x,
                    y,
                    ..node.layout
                }
            }
        };
        // An opacity-only layer holds the logical transform, which the
        // viewport-fixed overlay never inherited.
        (presented != node_scene_transform(node.source_style.layout.as_ref(), placed, false, None))
            .then_some(presented)
    }

    pub(super) fn hanging_branch_transform_with(
        &self,
        fixed: &ExtractedNode,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> AffineTransform {
        fixed
            .parent
            .and_then(|parent| self.nodes.get(&parent))
            .filter(|menu| !super::is_trigger_content(menu, fixed.id))
            .and_then(|menu| self.hanging_transform_with(menu.id, precomputed))
            .unwrap_or(AffineTransform::IDENTITY)
    }

    pub(super) fn resolved_local_opacity(&self, node: &KeptNode) -> f32 {
        if super::SceneTraits::has(node, super::SceneTraits::SPLITS_CHILDREN) {
            return local_opacity(node);
        }
        self.compositor
            .opacity(node.id)
            .unwrap_or_else(|| local_opacity(node))
    }

    /// Logical primitive opacity multiplied by compositor layer factors.
    pub fn compositor_paint_opacity(&self, node: StableNodeId, logical_opacity: f32) -> f32 {
        self.layered_paint_opacity(super::VisualNode::Node(node), logical_opacity, true)
    }

    /// [`Self::compositor_paint_opacity`] for one primitive: one painted
    /// outside its node's layer ([`super::ScenePrimitive::outside_own_layer`],
    /// a modal frame's scrim) leaves out that layer, which fades the card; triggered
    /// overlay surfaces and select menus use [`super::VisualNode::Overlay`] so
    /// their trigger stays unaffected and their floating surface follows its
    /// [`nana_ui_core::OverlayMount`].
    pub fn compositor_primitive_opacity(&self, primitive: &super::ScenePrimitive) -> f32 {
        let vn = super::primitive_visual_node(&self.nodes, primitive);
        self.layered_paint_opacity(vn, primitive.opacity, !primitive.outside_own_layer)
    }

    fn layered_paint_opacity(&self, vn: super::VisualNode, logical_opacity: f32, own: bool) -> f32 {
        if !self.compositor.has_presentation() {
            return logical_opacity.clamp(0.0, 1.0);
        }
        let tables = self.derived_projection();
        let factor = if own {
            tables.layer_factor(vn)
        } else {
            // Outside its node's own layer: under the layers above it.
            super::visual_parent_of(&self.nodes, vn).map_or(1.0, |above| tables.layer_factor(above))
        };
        (logical_opacity * factor).clamp(0.0, 1.0)
    }

    /// The opacity track the painter evaluates for a primitive of `vn`, and
    /// the layer opacity it stands for. One painted outside its node's own
    /// layer (`own` false) takes the track its node inherits instead: the
    /// visual parent's, unless the node or that parent composites as a
    /// group, which holds every track above it.
    fn gpu_opacity_for(
        &self,
        tables: &super::derived::SceneProjectionTables,
        vn: super::VisualNode,
        own: bool,
    ) -> (u32, Option<f32>) {
        if own {
            return tables.gpu_opacity(vn);
        }
        if matches!(vn, super::VisualNode::Overlay(_))
            || super::visual_is_opacity_group(&self.nodes, vn)
        {
            return (0, None);
        }
        match super::visual_parent_of(&self.nodes, vn) {
            Some(above) if !super::visual_is_opacity_group(&self.nodes, above) => {
                tables.gpu_opacity(above)
            }
            _ => (0, None),
        }
    }

    /// What this visual node's own layer does to the opacity below it: the
    /// presented opacity divided by the logical one it was derived from.
    pub(super) fn visual_layer_opacity_factor(&self, vn: super::VisualNode) -> f32 {
        if super::visual_is_opacity_group(&self.nodes, vn) {
            return 1.0;
        }
        let id = vn.node_id();
        let Some(extracted) = self.nodes.get(&id) else {
            return 1.0;
        };
        let triggered_menu =
            super::SceneTraits::has(extracted, super::SceneTraits::SPLITS_CHILDREN);
        match vn {
            super::VisualNode::Node(_) if triggered_menu => return 1.0,
            super::VisualNode::Overlay(_) if !triggered_menu => return 1.0,
            _ => {}
        }
        let Some(opacity) = self.compositor.opacity(id) else {
            return 1.0;
        };
        let logical = local_opacity(extracted);
        if logical.abs() < 1e-8 {
            opacity
        } else {
            opacity / logical
        }
    }

    /// Nested compositor opacity: product of visual-ancestor (and self) layer
    /// opacities.
    pub fn composed_layer_opacity(&self, node: StableNodeId) -> f32 {
        if !self.compositor.has_presentation() {
            return 1.0;
        }
        let mut opacity = 1.0;
        for (vn, extracted) in
            super::visual_ancestor_nodes(&self.nodes, super::VisualNode::Node(node))
        {
            match vn {
                super::VisualNode::Node(id) => {
                    if !super::SceneTraits::has(extracted, super::SceneTraits::SPLITS_CHILDREN)
                        && let Some(presented) = self.compositor.opacity(id)
                    {
                        opacity *= presented;
                    }
                }
                super::VisualNode::Overlay(id) => {
                    if super::SceneTraits::has(extracted, super::SceneTraits::SPLITS_CHILDREN)
                        && let Some(presented) = self.compositor.opacity(id)
                    {
                        let logical = local_opacity(extracted);
                        opacity *= if logical.abs() < 1e-8 {
                            presented
                        } else {
                            presented / logical
                        };
                    }
                }
            }
        }
        opacity.clamp(0.0, 1.0)
    }

    /// Nested compositor transform: outer layers then inner.
    pub fn composed_layer_transform(&self, node: StableNodeId) -> AffineTransform {
        if !self.compositor.has_presentation() {
            return AffineTransform::IDENTITY;
        }
        let mut chain = Vec::new();
        for id in super::ancestor_ids(&self.nodes, node) {
            if let Some(transform) = self.compositor.transform(id) {
                chain.push(transform);
            }
        }
        chain
            .into_iter()
            .rev()
            .fold(AffineTransform::IDENTITY, |acc, local| acc.then(local))
    }

    /// Handle indices for the GPU storage buffer (`0` = none). Shader
    /// evaluate looks up [`Self::motion_gpu_descriptors`]. Transform ids are
    /// only the node's own layer so the painter can strip that overlay without
    /// double-applying ancestor presentation. Opacity walks ancestors.
    pub fn compositor_gpu_motion_ids(&self, node: StableNodeId) -> (u32, u32) {
        if !self.compositor.has_presentation() {
            return (0, 0);
        }
        let tables = self.derived_projection();
        let vn = super::VisualNode::Node(node);
        (tables.gpu_transform_id(vn), tables.gpu_opacity(vn).0)
    }

    /// World transform and pivot encoded for GPU evaluate. The transform is
    /// the node's parent: the shader applies the overlay around
    /// `transform-origin` in its place, as the CPU layer snapshot does. The
    /// parent is resolved directly, not by inverting the layer, so a collapsed
    /// (zero-scale) overlay still encodes.
    pub fn compositor_gpu_encode_transform(
        &self,
        node: StableNodeId,
        composed: AffineTransform,
    ) -> (AffineTransform, [f32; 2]) {
        if !self.compositor.has_presentation() {
            return (composed, [0.0, 0.0]);
        }
        let tables = self.derived_projection();
        let transform_id = tables.gpu_transform_id(super::VisualNode::Node(node));
        let Some(extracted) = self.nodes.get(&node).filter(|_| transform_id != 0) else {
            return (composed, [0.0, 0.0]);
        };
        let parent = tables
            .draw_parent_state(node)
            .map(|state| state.0)
            .unwrap_or_else(|| self.draw_ancestor_state(extracted).0);
        let origin = tables
            .placed_origin(node)
            .unwrap_or([extracted.layout.x, extracted.layout.y]);
        let layout = nana_ui_runtime::LayoutBox {
            x: origin[0],
            y: origin[1],
            ..extracted.layout
        };
        let [ox, oy] = presentation_pivot(extracted).unwrap_or_else(|| {
            extracted
                .source_style
                .layout
                .resolved_transform_origin(layout.width, layout.height)
        });
        (parent, [layout.x + ox, layout.y + oy])
    }

    /// Paint opacity with the GPU-evaluated overlay factored out.
    pub fn compositor_gpu_encode_opacity(&self, node: StableNodeId, paint_opacity: f32) -> f32 {
        if !self.compositor.has_presentation() {
            return paint_opacity;
        }
        let tables = self.derived_projection();
        Self::apply_gpu_opacity_divisor(
            tables.gpu_opacity(super::VisualNode::Node(node)),
            paint_opacity,
        )
    }

    fn apply_gpu_opacity_divisor(
        (opacity_id, layer_opacity): (u32, Option<f32>),
        paint_opacity: f32,
    ) -> f32 {
        if opacity_id == 0 {
            return paint_opacity;
        }
        let Some(layer_op) = layer_opacity else {
            return paint_opacity;
        };
        if layer_op.abs() < 1e-8 {
            return 0.0;
        }
        (paint_opacity / layer_op).clamp(0.0, 1.0)
    }

    /// Encode compositor motion for one primitive. Primitives whose shader runs
    /// `motion.wgsl` `evaluate()` strip the overlay and receive GPU ids; others
    /// (such as masked paths, custom host renderers, or painter layer ops) keep
    /// CPU presentation.
    pub fn compositor_paint_encode(
        &self,
        node: StableNodeId,
        kind: &super::ScenePrimitiveKind,
        composed: AffineTransform,
        paint_opacity: f32,
    ) -> CompositorPaintEncode {
        self.paint_encode(
            super::VisualNode::Node(node),
            kind,
            composed,
            paint_opacity,
            true,
        )
    }

    /// [`Self::compositor_paint_encode`] for one primitive, which a modal
    /// frame's scrim encodes without its node's own opacity overlay (see
    /// [`Self::compositor_primitive_opacity`]).
    pub fn compositor_primitive_encode(
        &self,
        primitive: &super::ScenePrimitive,
        composed: AffineTransform,
        paint_opacity: f32,
    ) -> CompositorPaintEncode {
        let vn = super::primitive_visual_node(&self.nodes, primitive);
        self.paint_encode(
            vn,
            &primitive.kind,
            composed,
            paint_opacity,
            !primitive.outside_own_layer,
        )
    }

    fn paint_encode(
        &self,
        vn: super::VisualNode,
        kind: &super::ScenePrimitiveKind,
        composed: AffineTransform,
        paint_opacity: f32,
        own_opacity: bool,
    ) -> CompositorPaintEncode {
        if kind.evaluates_compositor_motion_on_gpu() && self.compositor.has_presentation() {
            let tables = self.derived_projection();
            let gpu_opacity = self.gpu_opacity_for(&tables, vn, own_opacity);
            let motion_ids = (tables.gpu_transform_id(vn), gpu_opacity.0);
            let (transform, transform_origin) = match vn {
                super::VisualNode::Node(node) if motion_ids.0 != 0 => {
                    if let Some(extracted) = self.nodes.get(&node) {
                        let parent = tables
                            .draw_parent_state(node)
                            .map(|state| state.0)
                            .unwrap_or_else(|| self.draw_ancestor_state(extracted).0);
                        let origin = tables
                            .placed_origin(node)
                            .unwrap_or([extracted.layout.x, extracted.layout.y]);
                        let layout = nana_ui_runtime::LayoutBox {
                            x: origin[0],
                            y: origin[1],
                            ..extracted.layout
                        };
                        let [ox, oy] = presentation_pivot(extracted).unwrap_or_else(|| {
                            extracted
                                .source_style
                                .layout
                                .resolved_transform_origin(layout.width, layout.height)
                        });
                        (parent, [layout.x + ox, layout.y + oy])
                    } else {
                        (composed, [0.0, 0.0])
                    }
                }
                _ => (composed, [0.0, 0.0]),
            };
            let opacity = Self::apply_gpu_opacity_divisor(gpu_opacity, paint_opacity);
            let (bounds_motion_id, clip_bounds) = match vn {
                super::VisualNode::Node(node)
                    if matches!(kind, super::ScenePrimitiveKind::Quad { .. }) =>
                {
                    let bounds_id = tables.gpu_clip_id(node);
                    if bounds_id != 0 {
                        (bounds_id, None)
                    } else {
                        (0, self.compositor.clip(node))
                    }
                }
                _ => (0, None),
            };
            CompositorPaintEncode {
                transform,
                transform_origin,
                opacity,
                motion_ids,
                bounds_motion_id,
                clip_bounds,
            }
        } else {
            let clip_bounds = match vn {
                super::VisualNode::Node(node)
                    if self.compositor.has_presentation()
                        && matches!(kind, super::ScenePrimitiveKind::Quad { .. }) =>
                {
                    self.compositor.clip(node)
                }
                _ => None,
            };
            CompositorPaintEncode {
                transform: composed,
                transform_origin: [0.0, 0.0],
                opacity: paint_opacity,
                motion_ids: (0, 0),
                bounds_motion_id: 0,
                clip_bounds,
            }
        }
    }

    pub fn max_filter_blur_cap(&self, node: StableNodeId) -> f32 {
        ColorFilter::blur_cap(
            self.nodes
                .get(&node)
                .is_some_and(|n| n.source_style.layout.paint.wide_filter_blur),
        )
    }

    pub fn gpu_filter_motion_extent_pad(&self, filter_motion_id: u32, cap: f32) -> f32 {
        let Some(index) = filter_motion_id.checked_sub(1) else {
            return 0.0;
        };
        let Some(desc) = self.compositor.gpu.descriptors.get(index as usize) else {
            return 0.0;
        };
        if !desc.is_live() {
            return 0.0;
        }
        let value_pad = |v: &nana_ui_core::MotionGpuValue| -> f32 {
            if v.kind != nana_ui_core::MOTION_GPU_KIND_FILTER {
                return 0.0;
            }
            let blur = if v.extra[2].is_finite() {
                v.extra[2].clamp(0.0, cap)
            } else {
                0.0
            };
            let shadow_blur = if v.extra2[1].is_finite() {
                v.extra2[1].clamp(0.0, cap)
            } else {
                0.0
            };
            let ox = if v.extra[3].is_finite() {
                v.extra[3].abs()
            } else {
                0.0
            };
            let oy = if v.extra2[0].is_finite() {
                v.extra2[0].abs()
            } else {
                0.0
            };
            blur.max(ox.max(oy) + shadow_blur)
        };
        let mut pad = value_pad(&desc.from).max(value_pad(&desc.to));
        let start = desc.keyframe_start as usize;
        let end = start.saturating_add(desc.keyframe_count as usize);
        if let Some(kfs) = self.compositor.gpu.keyframes.get(start..end) {
            for kf in kfs {
                pad = pad.max(value_pad(&kf.value));
            }
        }
        pad
    }

    pub(super) fn gpu_motion_id_for(&self, node: StableNodeId, property: u32) -> u32 {
        let Some(layer) = self.compositor.layer(node) else {
            return 0;
        };
        for binding in &layer.bindings {
            if binding.generation == 0 {
                continue;
            }
            let Some(descriptor) = self.compositor.gpu.descriptors.get(binding.index as usize)
            else {
                continue;
            };
            if descriptor.generation != binding.generation || !descriptor.is_live() {
                continue;
            }
            if descriptor.property == property {
                return binding.index.saturating_add(1);
            }
        }
        0
    }

    /// Active 1-based GPU descriptor slot for `AnimatableProperty::Clip` when its
    /// packed payload is `MOTION_GPU_KIND_CLIP` (returns `0` for legacy scalar
    /// `SharedElementResize::Clip` tracks).
    pub(super) fn gpu_clip_motion_id(&self, node: StableNodeId) -> u32 {
        let Some(layer) = self.compositor.layer(node) else {
            return 0;
        };
        for binding in &layer.bindings {
            if binding.generation == 0 {
                continue;
            }
            let Some(descriptor) = self.compositor.gpu.descriptors.get(binding.index as usize)
            else {
                continue;
            };
            if descriptor.generation != binding.generation || !descriptor.is_live() {
                continue;
            }
            if descriptor.property == 2 && descriptor.from.kind == MOTION_GPU_KIND_CLIP {
                return binding.index.saturating_add(1);
            }
        }
        0
    }
}

fn make_layer(
    node: StableNodeId,
    z_index: i32,
    snapshot: LayerSnapshot,
    surface_generation: u64,
) -> CompositorLayer {
    CompositorLayer {
        id: CompositorLayerId::from_node(node),
        node,
        kind: snapshot.kind,
        transform: snapshot.transform,
        opacity: snapshot.opacity,
        clip: snapshot.clip,
        effect: snapshot.effect,
        motion_streak: snapshot.motion_streak,
        bindings: snapshot.bindings,
        surface_generation,
        z_index,
    }
}

fn hold_elapsed(now: Duration, since: Duration, hold: Duration) -> bool {
    now.saturating_sub(since) >= hold
}

#[derive(Debug, Clone, PartialEq)]
struct LayerSnapshot {
    eligible: bool,
    eligible_since: Option<Duration>,
    kind: CompositorLayerKind,
    transform: AffineTransform,
    opacity: f32,
    has_opacity: bool,
    clip: Option<ClipRectValue>,
    effect: Option<ColorFilter>,
    motion_streak: Option<[f32; 2]>,
    bindings: Vec<CompositorMotionBinding>,
}

/// `placed` is where `node`'s box stands now ([`UiScene::placed_layout`]).
fn layer_snapshot(
    node: &ExtractedNode,
    placed: nana_ui_runtime::LayoutBox,
    store: &PresentationStore,
    now: Duration,
    frame_interval: Duration,
    descriptors: Option<&MotionDescriptorStore>,
) -> LayerSnapshot {
    let target = MotionTargetId::new(node.id.get());
    let mut bindings: Vec<CompositorMotionBinding> = Vec::new();
    let mut has_clip = false;
    let mut presentation_clip = None;
    let mut presentation_transform = None;
    let mut presentation_opacity = None;
    let mut presentation_filter = None;
    let mut eligible_since: Option<Duration> = None;
    if let Some(target) = target {
        for property in COMPOSITOR_PROPERTIES {
            let Some(track_id) = store.winning_track_id(target, property, now) else {
                continue;
            };
            if property.animation_class() != AnimationClass::Compositor {
                continue;
            }
            if let Some(overlay) = store.get(track_id) {
                let start = overlay.track.timing.start;
                eligible_since = Some(eligible_since.map_or(start, |prev| prev.min(start)));
            }
            if !bindings.iter().any(|binding| binding.track_id == track_id) {
                let advancing = store
                    .get(track_id)
                    .is_some_and(|overlay| track_changes_after(&overlay.track, now));
                let mut binding = CompositorMotionBinding::from_track(track_id, descriptors);
                if !advancing {
                    binding.generation = 0;
                }
                bindings.push(binding);
            }
            match property {
                AnimatableProperty::Transform => {
                    if let Some(MotionValue::Transform(value)) =
                        store.applied_value(target, property, now)
                    {
                        presentation_transform = Some(value);
                    }
                }
                AnimatableProperty::Opacity => {
                    if let Some(MotionValue::Scalar(value)) =
                        store.applied_value(target, property, now)
                    {
                        presentation_opacity = Some(value.clamp(0.0, 1.0));
                    }
                }
                AnimatableProperty::Clip => {
                    has_clip = true;
                    if let Some(MotionValue::Clip(value)) =
                        store.applied_value(target, property, now)
                    {
                        presentation_clip = Some(value);
                    }
                }
                AnimatableProperty::Filter => {
                    if let Some(MotionValue::Filter(value)) =
                        store.applied_value(target, property, now)
                    {
                        presentation_filter = Some(value.to_color_filter());
                    }
                }
                AnimatableProperty::ShaderParameter => {}
                _ => {}
            }
        }
    }
    for track_id in &node.compositor.bindings {
        // Extracted nodes may outlive a completed presence track: stopping
        // compositor motion does not require a style/layout extraction.
        // A stale binding must not keep its layer eligible forever.
        if store.get(*track_id).is_none()
            && descriptors
                .and_then(|store| store.handle_for(*track_id))
                .is_none()
        {
            continue;
        }
        if bindings.iter().any(|binding| binding.track_id == *track_id) {
            continue;
        }
        // It keeps the layer, but the shader gets no id for a track that
        // shows nothing now (one that ended without filling forwards): handed
        // one, it would draw the node without its own transform, which the
        // overlay was standing in for.
        let mut binding = CompositorMotionBinding::from_track(*track_id, descriptors);
        let shows = match store.get(*track_id) {
            Some(overlay) => track_changes_after(&overlay.track, now),
            None => descriptors
                .and_then(|store| store.evaluate_track(*track_id, now))
                .is_some_and(|sample| sample.applies),
        };
        if !shows {
            binding.generation = 0;
        }
        bindings.push(binding);
    }
    let eligible = !bindings.is_empty()
        || node.compositor.request_layer
        || presentation_transform.is_some()
        || presentation_opacity.is_some()
        || presentation_filter.is_some()
        || has_clip;
    let kind = if has_clip || presentation_filter.is_some() {
        CompositorLayerKind::FilterClip
    } else {
        CompositorLayerKind::TransformOpacity
    };
    let transform = match presentation_transform {
        Some(value) => affine_from_paint(node, placed, value),
        None => node_scene_transform(node.source_style.layout.as_ref(), placed, false, None),
    };
    let opacity = presentation_opacity.unwrap_or_else(|| local_opacity(node));
    let motion_streak = presentation_transform.and_then(|value| {
        let shutter = node.source_style.layout.paint.motion_shutter;
        // Closed, or not a number: no shutter.
        if shutter.is_nan() || shutter <= 0.0 {
            return None;
        }
        let exposure = frame_interval.as_secs_f32() * shutter.min(1.0);
        let velocity = target
            .and_then(|target| store.sample(target, AnimatableProperty::Transform, now))
            .map(|sample| sample.velocity);
        Some(match velocity {
            Some(MotionValue::Transform(velocity)) => {
                shutter_streak(node, placed, value, velocity, exposure)
            }
            _ => [0.0, 0.0],
        })
    });
    LayerSnapshot {
        eligible,
        eligible_since,
        kind,
        transform,
        opacity,
        has_opacity: presentation_opacity.is_some(),
        clip: presentation_clip,
        effect: presentation_filter,
        motion_streak,
        bindings,
    }
}

/// Where the centre of `node`'s box stood `exposure` seconds before `now`,
/// relative to where it stands now, under its own transform track only
/// (Issue #323): the value now and the value its velocity at `now` puts
/// `exposure` earlier. A cut has no velocity and draws no streak. At most
/// [`nana_ui_core::MAX_MOTION_STREAK`] long.
fn shutter_streak(
    node: &ExtractedNode,
    placed: nana_ui_runtime::LayoutBox,
    value: PaintTransform,
    velocity: PaintTransform,
    exposure: f32,
) -> [f32; 2] {
    let earlier = PaintTransform {
        a: value.a - velocity.a * exposure,
        b: value.b - velocity.b * exposure,
        c: value.c - velocity.c * exposure,
        d: value.d - velocity.d * exposure,
        e: value.e - velocity.e * exposure,
        f: value.f - velocity.f * exposure,
    };
    let centre = [
        placed.x + placed.width * 0.5,
        placed.y + placed.height * 0.5,
    ];
    let now_at = map_point(affine_from_paint(node, placed, value), centre);
    let then_at = map_point(affine_from_paint(node, placed, earlier), centre);
    let streak = [then_at[0] - now_at[0], then_at[1] - now_at[1]];
    let length = streak[0].hypot(streak[1]);
    if !length.is_finite() || length < 1e-3 {
        return [0.0, 0.0];
    }
    let keep = length.min(nana_ui_core::MAX_MOTION_STREAK) / length;
    [streak[0] * keep, streak[1] * keep]
}

fn map_point(transform: AffineTransform, [x, y]: [f32; 2]) -> [f32; 2] {
    let [a, b, c, d, e, f] = transform.0;
    let [g, h] = transform.1;
    let w = g * x + h * y + 1.0;
    let w = if w.abs() < 1e-6 { 1.0 } else { w };
    [(a * x + c * y + e) / w, (b * x + d * y + f) / w]
}

/// `transform` about `node`'s pivot, on the page, its box at `placed`.
fn affine_from_paint(
    node: &ExtractedNode,
    placed: nana_ui_runtime::LayoutBox,
    transform: PaintTransform,
) -> AffineTransform {
    let style = node.source_style.layout.as_ref();
    if style.transforms.transform_3d.is_some() {
        return node_scene_transform(style, placed, false, None);
    }
    let [ox, oy] = presentation_pivot(node)
        .unwrap_or_else(|| style.resolved_transform_origin(placed.width, placed.height));
    AffineTransform::from_matrix(transform.around_origin(placed.x, placed.y, ox, oy))
}

/// Where a presentation transform of `node` pivots, when its geometry says
/// so rather than its `transform-origin`: a modal frame turns about its card.
fn presentation_pivot(node: &ExtractedNode) -> Option<[f32; 2]> {
    node.widget_paint
        .as_deref()
        .and_then(|w| w.presentation_pivot)
}

/// Whether `track` samples differently at some clock after `now`: not
/// finished there (or at the exact end of a non-forwards-filling timed track
/// whose overlay still applies at `now == end`), and not frozen by a pause.
fn sample_changes_after(
    sample: &MotionSample,
    curve: MotionCurve,
    playback: AnimationPlayback,
) -> bool {
    playback.play_state != AnimationPlayState::Paused
        && (!sample.finished
            || (matches!(curve, MotionCurve::Easing(_) | MotionCurve::Steps { .. })
                && sample.applies
                && !playback.fill_mode.applies_forwards()))
}

fn track_changes_after(track: &MotionTrack, now: Duration) -> bool {
    if track.playback.play_state == AnimationPlayState::Paused {
        return false;
    }
    let sample = evaluate_track(track, now);
    sample_changes_after(&sample, track.curve, track.playback)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UiScene;
    use nana_ui_core::motion::{
        AnimationPlayback, Easing, MotionCurve, MotionTiming, MotionTo, MotionTrack, MotionValue,
    };
    use nana_ui_core::{LayoutStyle, PaintTransform};
    use nana_ui_runtime::{ComputedStyle, LayoutBox, NodeKind, NodeStyle};
    use std::sync::Arc;

    fn id(value: u64) -> StableNodeId {
        StableNodeId::new(value).unwrap()
    }

    fn node(value: u64, parent: Option<u64>, children: &[u64]) -> ExtractedNode {
        ExtractedNode {
            extracted_layout: None,
            custom_paint: None,
            chrome_radii: nana_ui_core::ChromeRadii::default(),
            id: id(value),
            kind: Arc::new(NodeKind::Element { tag: "div".into() }),
            parent: parent.map(id),
            visual_parent: None,
            overlay_visual_parent: None,
            children: Arc::new(children.iter().copied().map(id).collect()),
            layout: LayoutBox {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 80.0,
            },
            local_layout: Default::default(),
            layout_frame: nana_ui_runtime::LayoutFrame::Page,
            scroll_offset: nana_ui_runtime::ScrollOffset::default(),
            source_style: NodeStyle::default(),
            style: Arc::new(ComputedStyle {
                background: Some([0.2, 0.3, 0.4, 1.0]),
                ..ComputedStyle::default()
            }),
            text: None,
            text_metrics: None,
            text_layout: None,
            text_preserve_lines: false,
            z_index: 0,
            focused: false,
            editable: false,
            text_spans: Vec::new(),
            widget_paint: None,
            custom_render: None,
            drop_hover: None,
            document_text_selection: Vec::new(),
            document_text_selection_color: [0.0; 4],
            compositor: Default::default(),
            rich_text: None,
            rich_editor: None,
            glyph_presentation: None,
        }
    }

    fn opacity_track(
        track: u64,
        target: u64,
        start_ms: u64,
        duration_ms: u64,
        from: f32,
        to: f32,
    ) -> MotionTrack {
        MotionTrack::transition(
            MotionTrackId::new(track).unwrap(),
            MotionTargetId::new(target).unwrap(),
            AnimatableProperty::Opacity,
            MotionValue::Scalar(from),
            MotionValue::Scalar(to),
            MotionTiming::new(
                Duration::from_millis(start_ms),
                Duration::from_millis(duration_ms),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        )
    }

    fn transform_track(
        track: u64,
        target: u64,
        start_ms: u64,
        duration_ms: u64,
        from: PaintTransform,
        to: PaintTransform,
    ) -> MotionTrack {
        MotionTrack::transition(
            MotionTrackId::new(track).unwrap(),
            MotionTargetId::new(target).unwrap(),
            AnimatableProperty::Transform,
            MotionValue::Transform(from),
            MotionValue::Transform(to),
            MotionTiming::new(
                Duration::from_millis(start_ms),
                Duration::from_millis(duration_ms),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        )
    }

    fn width_track(track: u64, target: u64) -> MotionTrack {
        MotionTrack::transition(
            MotionTrackId::new(track).unwrap(),
            MotionTargetId::new(target).unwrap(),
            AnimatableProperty::Width,
            MotionValue::Scalar(10.0),
            MotionValue::Scalar(40.0),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        )
    }

    #[test]
    fn presentation_applies_before_promotion_and_survives_the_handoff() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        store.insert(
            transform_track(
                2,
                1,
                0,
                100,
                PaintTransform {
                    e: 20.0,
                    ..Default::default()
                },
                PaintTransform::default(),
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        let primitive_count = scene.primitive_count();
        for ms in [0, 8, 16] {
            let previous_epoch = scene.presentation_revision();
            scene.apply_presentation(&store, Duration::from_millis(ms), None);
            assert_eq!(scene.compositor_layer_count(), usize::from(ms >= 16));
            assert!((scene.compositor_paint_opacity(id(1), 1.0) - ms as f32 / 100.0).abs() < 1e-5);
            assert!(
                (scene.composed_layer_transform(id(1)).0[4] - 20.0 * (1.0 - ms as f32 / 100.0))
                    .abs()
                    < 1e-5
            );
            assert!(scene.presentation_revision() > previous_epoch);
            assert_eq!(scene.primitive_count(), primitive_count);
            assert_eq!(scene.nodes[&id(1)].source_style.layout.opacity, None);
        }
    }

    #[test]
    fn subtree_opacity_isolates_before_promotion_without_rebuilding_each_sample() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let mut store = PresentationStore::new();
        let mut track = opacity_track(1, 1, 0, 100, 0.0, 1.0);
        track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
        store.insert(track, MotionValue::Scalar(1.0));
        scene.apply_presentation(&store, Duration::ZERO, None);
        let revisions: Vec<_> = scene
            .primitives()
            .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
            .collect();
        assert_eq!(scene.compositor_layer_count(), 0);
        for ms in [0, 8, 16, 25, 50, 75, 100, 125] {
            scene.apply_presentation(&store, Duration::from_millis(ms), None);
            let groups = scene.opacity_groups(id(2));
            assert_eq!(groups.len(), 1);
            assert_eq!(groups[0].node, id(1));
            assert!((groups[0].opacity - (ms as f32 / 100.0).min(1.0)).abs() < 1e-5);
            assert_eq!(
                scene.compositor_paint_opacity(id(2), 1.0),
                1.0,
                "group alpha must not reach primitives"
            );
            assert_eq!(
                revisions,
                scene
                    .primitives()
                    .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
                    .collect::<Vec<_>>()
            );
            assert_eq!(scene.nodes[&id(1)].source_style.layout.opacity, None);
        }
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(130), None);
        assert!(scene.opacity_groups(id(2)).is_empty());
        assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
    }

    #[test]
    fn cancelling_a_pending_subtree_fade_removes_its_isolation() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::from_millis(8), None);
        assert_eq!(scene.compositor_layer_count(), 0);
        assert!((scene.opacity_groups(id(2))[0].opacity - 0.08).abs() < 1e-5);
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(9), None);
        assert!(scene.opacity_groups(id(2)).is_empty());
        assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
        assert!(!scene.compositor_needs_tick());
    }

    #[test]
    fn pending_parent_and_child_opacity_compose_and_clear_without_a_layer() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 100, 0.2, 0.8),
            MotionValue::Scalar(1.0),
        );
        store.insert(
            opacity_track(2, 2, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        for ms in [0, 8] {
            scene.apply_presentation(&store, Duration::from_millis(ms), None);
            let progress = ms as f32 / 100.0;
            let expected = (0.2 + 0.6 * progress) * progress;
            let groups = scene.opacity_groups(id(2));
            assert_eq!(groups.len(), 1);
            assert!(
                (scene.compositor_paint_opacity(id(2), 1.0) * groups[0].opacity - expected).abs()
                    < 1e-5
            );
            assert!((scene.composed_layer_opacity(id(2)) - expected).abs() < 1e-5);
            assert_eq!(scene.compositor_layer_count(), 0);
        }
        let epoch = scene.presentation_revision();
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(9), None);
        assert_eq!(scene.compositor_paint_opacity(id(2), 1.0), 1.0);
        assert_eq!(scene.compositor_layer_count(), 0);
        assert!(!scene.compositor_needs_tick());
        assert!(scene.presentation_revision() > epoch);
    }

    #[test]
    fn pending_transform_updates_visibility_and_is_forgotten_on_removal() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let viewport = crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 150.0,
            height: 100.0,
        };
        assert!(!scene.visible_operations(viewport).unwrap().is_empty());
        let mut store = PresentationStore::new();
        store.insert(
            transform_track(
                1,
                1,
                0,
                100,
                PaintTransform {
                    e: 200.0,
                    ..Default::default()
                },
                PaintTransform::default(),
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, Duration::ZERO, None);
        assert!(scene.visible_operations(viewport).unwrap().is_empty());
        assert_eq!(scene.compositor_layer_count(), 0);
        scene.apply_delta([], [id(1)]);
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(8), None);
        assert!(!scene.compositor_needs_tick());
    }

    /// A painter keys a frame by the scene's instance and its presentation
    /// epoch, and plans a frame with motion in it differently from one at
    /// rest. Removing the last moving box leaves the scene saying motion is
    /// live until the next presentation, which has no box left to look at:
    /// that presentation is still a new frame, or the painter keeps the plan
    /// it made for a scene in motion.
    #[test]
    fn the_presentation_after_the_last_moving_box_is_removed_is_a_new_frame() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            transform_track(
                1,
                1,
                0,
                100,
                PaintTransform {
                    e: 200.0,
                    ..Default::default()
                },
                PaintTransform::default(),
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, Duration::ZERO, None);
        assert!(scene.compositor_gpu_motion_active());

        scene.apply_delta([], [id(1)]);
        assert!(
            scene.compositor_gpu_motion_active(),
            "a delta samples no motion: the scene still says what the last presentation saw"
        );
        let painted = (scene.instance_id(), scene.presentation_revision());
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(8), None);
        assert!(!scene.compositor_gpu_motion_active());
        assert_ne!(
            (scene.instance_id(), scene.presentation_revision()),
            painted,
            "a frame painted before this presentation was planned for a scene in motion"
        );

        // At rest, a presentation with nothing to look at is the same frame.
        let painted = (scene.instance_id(), scene.presentation_revision());
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(16), None);
        assert_eq!(
            (scene.instance_id(), scene.presentation_revision()),
            painted
        );
    }

    #[test]
    fn opacity_overlay_promotes_after_hold_and_keeps_logical_style() {
        let mut scene = UiScene::new();
        let mut overlay = node(1, None, &[]);
        overlay.source_style.layout = Arc::new(
            LayoutStyle {
                opacity: Some(1.0),
                ..LayoutStyle::default()
            }
            .background([0.1, 0.2, 0.3, 1.0]),
        );
        scene.apply_delta([overlay.clone()], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(7, 1, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::ZERO, None);
        assert!(
            scene.compositor_layer(id(1)).is_none(),
            "promote hold is {}ms",
            LAYER_PROMOTE_HOLD.as_millis()
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let layer = scene
            .compositor_layer(id(1))
            .expect("layer after promote hold");
        assert_eq!(layer.id, CompositorLayerId::from_node(id(1)));
        assert!((layer.opacity - 0.16).abs() > 0.0);
        assert_eq!(
            scene.nodes[&id(1)].source_style.layout.opacity,
            Some(1.0),
            "logical extracted style stays the target"
        );
        match store.applied_value(
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
            LAYER_PROMOTE_HOLD,
        ) {
            Some(MotionValue::Scalar(value)) => assert!((value - layer.opacity).abs() < 1e-5),
            other => panic!("expected presentation opacity, got {other:?}"),
        }
    }

    #[test]
    fn time_only_frames_keep_layer_identity_and_primitive_cache() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            transform_track(
                3,
                1,
                0,
                200,
                PaintTransform::default(),
                PaintTransform {
                    e: 40.0,
                    ..PaintTransform::default()
                },
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let first_id = scene.compositor_layer(id(1)).unwrap().id;
        let prims = scene.primitive_count();
        let first_e = scene.compositor_layer(id(1)).unwrap().transform.0[4];
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(16), None);
        let second = scene.compositor_layer(id(1)).unwrap();
        assert_eq!(second.id, first_id);
        assert_eq!(scene.primitive_count(), prims);
        assert_ne!(first_e, second.transform.0[4]);
    }

    #[test]
    fn short_overlay_does_not_promote_and_gap_reuses_identity() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 8, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::from_millis(8), None);
        assert!(
            scene.compositor_layer(id(1)).is_none(),
            "overlay shorter than promote hold {}ms must not create a layer",
            LAYER_PROMOTE_HOLD.as_millis()
        );

        store = PresentationStore::new();
        store.insert(
            opacity_track(2, 1, 0, 400, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let identity = scene.compositor_layer(id(1)).unwrap().id;
        store = PresentationStore::new();
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(50), None);
        assert_eq!(
            scene.compositor_layer(id(1)).unwrap().id,
            identity,
            "first empty apply only starts PendingDemote; identity stays"
        );
        store.insert(
            opacity_track(3, 1, 80, 400, 0.2, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(50), None);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().id, identity);

        scene.apply_presentation(
            &PresentationStore::new(),
            LAYER_PROMOTE_HOLD + Duration::from_millis(51),
            None,
        );
        assert!(scene.compositor_layer(id(1)).is_some());
        scene.apply_presentation(
            &PresentationStore::new(),
            LAYER_PROMOTE_HOLD
                + Duration::from_millis(51)
                + LAYER_DEMOTE_HOLD
                + Duration::from_millis(1),
            None,
        );
        assert!(scene.compositor_layer(id(1)).is_none());
    }

    #[test]
    fn nested_opacity_and_transform_compose() {
        let mut scene = UiScene::new();
        let mut parent = node(1, None, &[2]);
        let mut child = node(2, Some(1), &[]);
        parent.source_style.layout = Arc::new(LayoutStyle {
            opacity: Some(1.0),
            ..LayoutStyle::default()
        });
        child.source_style.layout = Arc::new(LayoutStyle {
            opacity: Some(1.0),
            ..LayoutStyle::default()
        });
        scene.apply_delta([parent, child], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 200, 0.5, 0.5),
            MotionValue::Scalar(1.0),
        );
        store.insert(
            opacity_track(2, 2, 0, 200, 0.5, 0.5),
            MotionValue::Scalar(1.0),
        );
        store.insert(
            transform_track(
                3,
                1,
                0,
                200,
                PaintTransform {
                    e: 10.0,
                    ..PaintTransform::default()
                },
                PaintTransform {
                    e: 10.0,
                    ..PaintTransform::default()
                },
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        store.insert(
            transform_track(
                4,
                2,
                0,
                200,
                PaintTransform {
                    f: 5.0,
                    ..PaintTransform::default()
                },
                PaintTransform {
                    f: 5.0,
                    ..PaintTransform::default()
                },
            ),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        assert!(scene.compositor_layer(id(1)).is_some());
        assert!(scene.compositor_layer(id(2)).is_some());
        assert!((scene.composed_layer_opacity(id(2)) - 0.25).abs() < 1e-5);
        let composed = scene.composed_layer_transform(id(2));
        assert!(
            (composed.0[4] - 10.0).abs() < 1e-3,
            "parent translate X, got {:?}",
            composed.0
        );
        assert!(
            (composed.0[5] - 5.0).abs() < 1e-3,
            "child translate Y, got {:?}",
            composed.0
        );
    }

    #[test]
    fn promoting_an_ancestor_layer_culls_its_descendants_like_a_cold_rebuild() {
        let viewport = crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 120.0,
            height: 120.0,
        };
        let translate = |track, target, e| {
            transform_track(
                track,
                target,
                0,
                200,
                PaintTransform {
                    e,
                    ..PaintTransform::default()
                },
                PaintTransform {
                    e,
                    ..PaintTransform::default()
                },
            )
        };
        let tree = || [node(1, None, &[2]), node(2, Some(1), &[])];
        // The child is a layer first; the retained index is built with the
        // parent still static, so both backgrounds are on screen.
        let mut scene = UiScene::new();
        scene.apply_delta(tree(), []);
        let mut store = PresentationStore::new();
        store.insert(
            translate(2, 2, 0.0),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let before = scene.visible_operations(viewport).unwrap();
        assert!(!before.is_empty());
        // Promoting the parent moves both far outside the viewport: the
        // child's own transform is unchanged, only its layer parent is new.
        store.insert(
            translate(1, 1, 500.0),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let retained = scene.visible_operations(viewport).unwrap();

        let mut cold = UiScene::new();
        cold.apply_delta(tree(), []);
        cold.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        assert_eq!(retained, cold.visible_operations(viewport).unwrap());
        assert!(
            retained.len() < before.len(),
            "the moved backgrounds must be culled, got {retained:?}"
        );
    }

    #[test]
    fn presentation_changes_move_epoch_and_damage_together_and_keep_the_instance() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let stream = scene.scene_stream_id();
        let counters = |scene: &UiScene| {
            (
                scene.instance_id(),
                scene.presentation_revision(),
                scene.damage_revision(),
            )
        };
        #[track_caller]
        fn assert_presentation_changed(scene: &UiScene, before: (u64, u64, u64), what: &str) {
            assert_eq!(
                scene.instance_id(),
                before.0,
                "{what}: the content is the same"
            );
            assert_ne!(
                scene.presentation_revision(),
                before.1,
                "{what}: a new epoch"
            );
            assert!(
                scene.damage_revision() > before.2,
                "{what}: a new epoch without damage"
            );
            assert_eq!(
                scene.damage_since(scene.scene_stream_id(), before.2),
                None,
                "{what}: no rect bounds a presentation change"
            );
        }

        let before = counters(&scene);
        scene.set_surface_generation(7);
        assert_presentation_changed(&scene, before, "surface generation");
        let before = counters(&scene);
        scene.set_surface_generation(7);
        assert_eq!(counters(&scene), before, "the surface generation it has");

        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 400, 0.2, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        for tick in 1..=3 {
            let now = LAYER_PROMOTE_HOLD + Duration::from_millis(16 * tick);
            let before = counters(&scene);
            scene.apply_presentation(&store, now, None);
            assert_presentation_changed(&scene, before, "opacity sample");
            let before = counters(&scene);
            scene.apply_presentation(&store, now, None);
            assert_eq!(counters(&scene), before, "the sample it presents");
        }
        assert_eq!(scene.scene_stream_id(), stream);
    }

    #[test]
    fn topology_change_bumps_instance_id_motion_tick_does_not() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 400, 0.2, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        let before = scene.instance_id();
        let before_layer = scene.compositor_layer(id(1)).unwrap().id;
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(32), None);
        assert_eq!(scene.instance_id(), before);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().id, before_layer);

        let child = node(2, Some(1), &[]);
        let mut parent = node(1, None, &[2]);
        parent.compositor.bindings = scene
            .compositor_layer(id(1))
            .unwrap()
            .bindings
            .iter()
            .map(|b| b.track_id)
            .collect();
        scene.apply_delta([parent, child], []);
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(32), None);
        assert_ne!(
            scene.instance_id(),
            before,
            "adding a child is topology; instance_id must bump"
        );
        let after_topo = scene.instance_id();
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD + Duration::from_millis(48), None);
        assert_eq!(scene.instance_id(), after_topo);
    }

    #[test]
    fn extract_binds_compositor_overlay_without_baking_presentation() {
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
        let mut world = UiWorld::new();
        let node = id(1);
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let extracted = world.extract_nodes(&[node]);
        assert_eq!(
            extracted[0].source_style.layout.opacity, None,
            "logical style stays the target (unset = 1.0)"
        );
        assert!(!extracted[0].compositor.bindings.is_empty());
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            LAYER_PROMOTE_HOLD,
            Some(world.motion_descriptors()),
        );
        let layer = scene.compositor_layer(node).expect("promoted overlay");
        let expected = world
            .motion_descriptors()
            .handle_for(layer.bindings[0].track_id)
            .unwrap_or(MotionHandle::NULL);
        assert_eq!(layer.bindings[0].generation, expected.generation());
        assert_eq!(layer.bindings[0].index, expected.index());
        assert!(layer.opacity < 1.0);
    }

    #[test]
    fn layout_width_overlay_does_not_promote() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(width_track(9, 1), MotionValue::Scalar(40.0));
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        assert!(scene.compositor_layer(id(1)).is_none());
    }

    #[test]
    fn surface_generation_is_recorded_on_layers() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        scene.request_compositor_layer(id(1));
        scene.apply_presentation(&PresentationStore::new(), Duration::ZERO, None);
        scene.apply_presentation(&PresentationStore::new(), LAYER_PROMOTE_HOLD, None);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().surface_generation, 0);
        scene.set_surface_generation(7);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().surface_generation, 7);
        assert_eq!(scene.surface_generation(), 7);
    }

    #[test]
    fn hysteresis_locks_16ms_promote_and_120ms_demote() {
        assert_eq!(LAYER_PROMOTE_HOLD, Duration::from_millis(16));
        assert_eq!(LAYER_DEMOTE_HOLD, Duration::from_millis(120));

        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 400, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::from_millis(15), None);
        assert!(
            scene.compositor_layer(id(1)).is_none(),
            "15ms < 16ms promote hold must not create a layer"
        );
        scene.apply_presentation(&store, Duration::from_millis(16), None);
        let identity = scene
            .compositor_layer(id(1))
            .expect("layer at exactly 16ms")
            .id;

        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(16), None);
        assert_eq!(scene.compositor_layer(id(1)).unwrap().id, identity);
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(18), None);
        assert!(
            scene.compositor_layer(id(1)).is_some(),
            "2ms after empty apply is still inside the 120ms demote hold"
        );
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(135), None);
        assert!(
            scene.compositor_layer(id(1)).is_some(),
            "119ms after empty apply must keep the layer; DEMOTE=2ms would have dropped it"
        );
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(136), None);
        assert!(
            scene.compositor_layer(id(1)).is_none(),
            "120ms after empty apply must demote"
        );
    }

    #[test]
    fn completed_track_does_not_survive_through_stale_extraction_bindings() {
        let mut scene = UiScene::new();
        let mut extracted = node(1, None, &[]);
        let track = opacity_track(1, 1, 0, 100, 0.0, 1.0);
        extracted.compositor.bindings.push(track.id);
        scene.apply_delta([extracted], []);
        let mut store = PresentationStore::new();
        store.insert(track, MotionValue::Scalar(1.0));
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        assert!(scene.compositor_needs_tick());
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(100), None);
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(220), None);
        assert!(!scene.compositor_needs_tick());
        assert_eq!(scene.compositor_layer_count(), 0);
    }

    #[test]
    fn compositor_request_clear_demotes_and_stops_tick() {
        use nana_ui_runtime::{DocumentId, MutationQueue, UiWorld};
        let mut world = UiWorld::new();
        let node = id(1);
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        world.commit(queue).unwrap();
        world.request_compositor_layer(node);
        let mut scene = UiScene::new();
        scene.apply_delta(world.extract_nodes(&[node]), []);
        assert!(scene.compositor_layer_requested(node));
        scene.apply_presentation(
            world.presentation_store(),
            Duration::ZERO,
            Some(world.motion_descriptors()),
        );
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(16),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_layer(node).is_some());

        world.clear_compositor_layer_request(node);
        scene.apply_delta(world.extract_nodes(&[node]), []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(16),
            Some(world.motion_descriptors()),
        );
        assert!(
            !scene.compositor_layer_requested(node),
            "extract with request_layer=false must drop the scene request"
        );
        assert!(
            scene.compositor_layer(node).is_some(),
            "clear starts demote hold; the layer stays through 120ms"
        );
        assert!(scene.compositor_needs_tick());

        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(18),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_layer(node).is_some());
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(135),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_layer(node).is_some());
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(136),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_layer(node).is_none());
        assert!(
            !scene.compositor_needs_tick(),
            "requested and phases must drain after demote"
        );
    }

    /// The packed tables are cached on the store's epoch and capacity, both of
    /// which start the same in every store. Re-pointing a scene at another
    /// document's motion would otherwise keep serving the first one's slab.
    #[test]
    fn repointing_a_scene_at_another_store_repacks_the_slab() {
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
        let animated = |to: f32| {
            let node = id(1);
            let mut world = UiWorld::new();
            let mut queue = MutationQueue::new();
            queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
            queue.start_animation(
                AnimationSpec::new(
                    AnimationId::new(1).unwrap(),
                    node,
                    Duration::ZERO,
                    Duration::from_millis(400),
                    Duration::from_millis(16),
                    Easing::Linear,
                )
                .with_property(AnimatableProperty::Opacity)
                .with_range(
                    MotionValue::Scalar(0.0),
                    MotionTo::Value(MotionValue::Scalar(to)),
                ),
            );
            world.commit(queue).unwrap();
            world.advance_animations(Duration::ZERO);
            world
        };
        let first = animated(1.0);
        let second = animated(0.25);
        assert_eq!(
            first.motion_descriptors().structure_epoch(),
            second.motion_descriptors().structure_epoch(),
            "independent documents do reach the same epoch"
        );

        let mut scene = UiScene::new();
        scene.apply_delta(first.extract_nodes(&[id(1)]), []);
        scene.apply_presentation(
            first.presentation_store(),
            Duration::from_millis(16),
            Some(first.motion_descriptors()),
        );
        let packed = scene.motion_gpu_descriptors().to_vec();

        scene.apply_presentation(
            second.presentation_store(),
            Duration::from_millis(16),
            Some(second.motion_descriptors()),
        );
        assert_eq!(
            scene.motion_gpu_source(),
            second.motion_descriptors().source()
        );
        assert_ne!(
            scene.motion_gpu_descriptors(),
            packed.as_slice(),
            "the other store's descriptors must replace the packed slab"
        );
    }

    #[test]
    fn flush_steady_compositor_frames_do_not_rebuild_descriptor_slab() {
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
        let mut world = UiWorld::new();
        let node = id(1);
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut scene = UiScene::new();
        scene.apply_delta(world.extract_nodes(&[node]), []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(16),
            Some(world.motion_descriptors()),
        );
        let layer = scene.compositor_layer(node).expect("promoted");
        let epoch = world.motion_descriptors().structure_epoch();
        let capacity = world.motion_descriptors().slot_capacity();
        let generation = layer.bindings[0].generation;
        let binding_index = layer.bindings[0].index;
        let identity = layer.id;

        world.advance_animations(Duration::from_millis(32));
        scene.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        world.advance_animations(Duration::from_millis(48));
        scene.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        let second = scene.compositor_layer(node).expect("steady layer");
        assert_eq!(second.id, identity);
        assert_eq!(second.bindings[0].generation, generation);
        assert_eq!(world.motion_descriptors().structure_epoch(), epoch);
        assert_eq!(world.motion_descriptors().slot_capacity(), capacity);
        assert_eq!(
            scene.motion_gpu_structure_epoch(),
            world.motion_descriptors().structure_epoch()
        );
        let packed = scene.motion_gpu_descriptors();
        assert!(packed[binding_index as usize].is_live());
        scene.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        assert_eq!(
            scene.motion_gpu_structure_epoch(),
            world.motion_descriptors().structure_epoch(),
            "steady timestamps must not rebuild the GPU pack"
        );
        let (_, opacity_id) = scene.compositor_gpu_motion_ids(node);
        assert_eq!(opacity_id, binding_index.saturating_add(1));
        let paint = scene.compositor_paint_opacity(node, 1.0);
        let encoded = scene.compositor_gpu_encode_opacity(node, paint);
        let layer = scene.compositor_layer(node).expect("layer");
        assert!((encoded * layer.opacity - paint).abs() < 1e-5);
        assert_eq!(
            layer.bindings[0].handle(),
            MotionHandle::from_parts(binding_index, generation)
        );
    }

    #[test]
    fn text_and_quad_share_ancestor_opacity_isolation() {
        use nana_ui_runtime::{
            AnimationId, AnimationSpec, DocumentId, MutationQueue, TextContent, UiWorld,
        };
        let parent = id(1);
        let child = id(2);
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.create(
            child,
            DocumentId::new(1).unwrap(),
            NodeKind::Element { tag: "span".into() },
        );
        queue.insert(parent, child, None);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                parent,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut extracted = world.extract_nodes(&[parent, child]);
        for node in &mut extracted {
            if node.id == parent {
                node.source_style.layout =
                    Arc::new(LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0]));
                node.style = Arc::new(ComputedStyle {
                    background: Some([1.0, 0.0, 0.0, 1.0]),
                    ..ComputedStyle::default()
                });
                node.layout = LayoutBox {
                    x: 0.0,
                    y: 0.0,
                    width: 80.0,
                    height: 80.0,
                };
            }
            if node.id == child {
                node.text = Some(TextContent { value: "Hi".into() });
                node.style = Arc::new(ComputedStyle::with(|s| {
                    s.color = Some([1.0, 1.0, 1.0, 1.0]);
                    s.font_size = 16.0;
                }));
                node.layout = LayoutBox {
                    x: 8.0,
                    y: 8.0,
                    width: 64.0,
                    height: 24.0,
                };
            }
        }
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(200),
            Some(world.motion_descriptors()),
        );
        let layer = scene.compositor_layer(parent).expect("promoted");
        assert!(
            layer.opacity > 0.2 && layer.opacity < 0.8,
            "mid-run overlay {}",
            layer.opacity
        );

        let mut saw_quad = false;
        let mut saw_text = false;
        for primitive in scene.primitives() {
            let draw = scene.draw_primitive(primitive.id).expect("draw");
            let encode = scene.compositor_paint_encode(
                draw.node,
                &draw.kind,
                draw.transform,
                draw.paint_opacity,
            );
            match &draw.kind {
                crate::ScenePrimitiveKind::Text { .. } => {
                    saw_text = true;
                    assert!(
                        (encode.opacity - draw.paint_opacity).abs() < 1e-5,
                        "Text grouped under ancestor opacity keeps opacity {}, got {}",
                        draw.paint_opacity,
                        encode.opacity
                    );
                    assert_eq!(encode.motion_ids, (0, 0));
                    assert!(
                        (draw.paint_opacity - 1.0).abs() < 1e-5,
                        "text paints fully inside its ancestor's group: {} (group {})",
                        draw.paint_opacity,
                        layer.opacity
                    );
                    let group = &scene.opacity_groups(draw.node)[0];
                    assert!(
                        group.opacity_motion_id != 0,
                        "the group must own the text fade on GPU"
                    );
                    assert!(
                        (group.opacity - 1.0).abs() < 1e-5,
                        "GPU-animated opacity group keeps rest opacity 1.0, got {}",
                        group.opacity
                    );
                }
                crate::ScenePrimitiveKind::Quad { .. } => {
                    saw_quad = true;
                    assert_eq!(encode.motion_ids.1, 0, "grouped Quad must not fade twice");
                    assert!(
                        (encode.opacity - 1.0).abs() < 1e-5,
                        "Quad paints fully inside the opacity group"
                    );
                }
                _ => {}
            }
        }
        assert!(saw_quad && saw_text, "parent quad and child text required");
    }

    #[test]
    fn a_painted_node_follows_its_compositor_animation_like_built_in_paint() {
        use nana_ui_runtime::{
            AnimationId, AnimationSpec, DocumentId, MutationQueue, PaintOp, PaintPath,
            PaintRecording, ResolvedPaint, UiWorld,
        };
        let node = id(1);
        let mut world = UiWorld::new();
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut extracted = world.extract_nodes(&[node]);
        // A triangle stays a path mesh (a rectangle would be drawn as a quad).
        let mut square = PaintPath::new();
        square
            .move_to(0.0, 0.0)
            .line_to(20.0, 0.0)
            .line_to(0.0, 20.0)
            .close();
        extracted[0].layout = LayoutBox {
            x: 0.0,
            y: 0.0,
            width: 80.0,
            height: 80.0,
        };
        extracted[0].style = Arc::new(ComputedStyle {
            background: Some([1.0, 0.0, 0.0, 1.0]),
            ..ComputedStyle::default()
        });
        extracted[0].custom_paint = Some(Arc::new(PaintRecording {
            behind_children: vec![
                PaintOp::DrawDefault,
                PaintOp::FillPath {
                    path: Arc::new(square),
                    paint: ResolvedPaint::Solid([0.0, 0.0, 1.0, 1.0]),
                },
            ],
            over_children: Vec::new(),
        }));
        let mut scene = UiScene::new();
        scene.apply_delta(extracted, []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(200),
            Some(world.motion_descriptors()),
        );
        let layer = scene.compositor_layer(node).expect("promoted");
        assert!(layer.opacity > 0.2 && layer.opacity < 0.8);
        let mut saw_path = false;
        for primitive in scene.primitives() {
            let draw = scene.draw_primitive(primitive.id).expect("draw");
            let encode = scene.compositor_paint_encode(
                draw.node,
                &draw.kind,
                draw.transform,
                draw.paint_opacity,
            );
            if let crate::ScenePrimitiveKind::Path { .. } = &draw.kind {
                saw_path = true;
                assert_eq!(
                    encode.motion_ids,
                    (0, 0),
                    "a painted path inside a promoted opacity group defers fade to the group"
                );
                let group = &scene.opacity_groups(node)[0];
                assert_ne!(group.opacity_motion_id, 0);
                assert!(
                    (encode.opacity - 1.0).abs() < 1e-5 && (group.opacity - 1.0).abs() < 1e-5,
                    "group fade runs on GPU (encode {}, group {})",
                    encode.opacity,
                    group.opacity
                );
            }
        }
        assert!(saw_path);
    }

    #[test]
    fn opacity_groups_are_not_compositor_layers() {
        let mut scene = UiScene::new();
        let mut parent = node(1, None, &[2]);
        parent.source_style.layout = Arc::new(
            LayoutStyle {
                opacity: Some(0.5),
                ..LayoutStyle::default()
            }
            .background([1.0, 0.0, 0.0, 1.0]),
        );
        scene.apply_delta([parent, node(2, Some(1), &[])], []);
        assert!(!scene.opacity_groups(id(2)).is_empty());
        assert!(scene.compositor_layers().next().is_none());
    }

    #[test]
    fn a_deeper_tree_does_not_change_what_a_group_query_answers() {
        // The memo is what keeps `opacity_groups` off the per-primitive
        // ancestor walk. It may not change the answer, and it must notice when
        // a style below it did.
        let mut scene = UiScene::new();
        let mut chain = Vec::new();
        for level in 1..=12u64 {
            let children: Vec<u64> = if level == 12 { vec![] } else { vec![level + 1] };
            let mut entry = node(level, (level > 1).then(|| level - 1), &children);
            if level == 1 {
                entry.source_style.layout = Arc::new(
                    LayoutStyle {
                        opacity: Some(0.5),
                        ..LayoutStyle::default()
                    }
                    .background([1.0, 0.0, 0.0, 1.0]),
                );
            }
            chain.push(entry);
        }
        scene.apply_delta(chain, []);
        let deep = scene.opacity_groups(id(12));
        assert_eq!(deep.len(), 1, "one translucent ancestor, however deep");
        assert_eq!(deep[0].node, id(1));
        // Asked twice, answered from the memo the second time, and the same.
        assert_eq!(scene.opacity_groups(id(12)).to_vec(), deep.to_vec());
        // The ancestor stops being a group; the memo must not outlive that.
        let mut opaque = node(1, None, &[2]);
        opaque.source_style.layout =
            Arc::new(LayoutStyle::default().background([1.0, 0.0, 0.0, 1.0]));
        scene.apply_delta([opaque], []);
        assert!(
            scene.opacity_groups(id(12)).is_empty(),
            "a style change upstream has to reach every node under it"
        );
    }

    #[test]
    fn compositor_needs_tick_does_not_require_cpu_frame_interval() {
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
        let mut world = UiWorld::new();
        let node = id(1);
        let mut queue = MutationQueue::new();
        queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
        queue.start_animation(
            AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(1.0)),
            ),
        );
        world.commit(queue).unwrap();
        world.advance_animations(Duration::ZERO);
        let mut scene = UiScene::new();
        scene.apply_delta(world.extract_nodes(&[node]), []);
        scene.apply_presentation(
            world.presentation_store(),
            Duration::from_millis(16),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_needs_tick());
        assert_eq!(
            world.next_animation_deadline(),
            Some(Duration::from_millis(400))
        );
        world.sync_presentation_clock(Duration::from_millis(80));
        scene.apply_presentation(
            world.presentation_store(),
            world.animation_now(),
            Some(world.motion_descriptors()),
        );
        assert!(scene.compositor_needs_tick());
        assert_eq!(
            world.next_animation_deadline(),
            Some(Duration::from_millis(400)),
            "host compositor ticks must not invent CPU frame-interval deadlines"
        );
        assert_eq!(
            world
                .advance_animations(Duration::from_millis(80))
                .animation_deadlines_scanned,
            0
        );
    }

    /// A fade that holds its end value (chrome faded out and left hidden)
    /// keeps showing that value, but nothing about it changes any more: the
    /// window must not keep presenting for it. Same for a paused one.
    #[test]
    fn settled_compositor_motion_stops_ticking() {
        use nana_ui_core::motion::{
            AnimationFillMode, AnimationIteration, AnimationPlayState, AnimationPlayback,
        };
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};
        let fade = |animation: u64, node: StableNodeId, playback: AnimationPlayback| {
            AnimationSpec::new(
                AnimationId::new(animation).unwrap(),
                node,
                Duration::ZERO,
                Duration::from_millis(200),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(1.0),
                MotionTo::Value(MotionValue::Scalar(0.0)),
            )
            .with_playback(playback)
        };
        let held = AnimationPlayback::running(
            AnimationIteration::Count(1),
            Default::default(),
            AnimationFillMode::Forwards,
        );
        let run = |playback: AnimationPlayback| {
            let mut world = UiWorld::new();
            let node = id(1);
            let mut queue = MutationQueue::new();
            queue.create(node, DocumentId::new(1).unwrap(), NodeKind::Document);
            queue.start_animation(fade(1, node, playback));
            world.commit(queue).unwrap();
            let mut scene = UiScene::new();
            scene.apply_delta(world.extract_nodes(&[node]), []);
            let mut ticks = Vec::new();
            for millis in [0u64, 50, 100, 150, 400, 800, 1200] {
                let now = Duration::from_millis(millis);
                world.advance_animations(now);
                world.sync_presentation_clock(now);
                scene.apply_presentation(
                    world.presentation_store(),
                    world.animation_now(),
                    Some(world.motion_descriptors()),
                );
                ticks.push(scene.compositor_needs_tick());
            }
            (scene, node, ticks)
        };

        let (scene, node, ticks) = run(held);
        assert!(ticks[1], "a running fade ticks");
        assert!(
            !ticks[ticks.len() - 1],
            "a finished fade that holds its end value must stop ticking: {ticks:?}"
        );
        if let Some(layer) = scene.compositor_layer(node) {
            assert_eq!(layer.opacity, 0.0, "the held value still shows");
        }

        let paused = AnimationPlayback {
            play_state: AnimationPlayState::Paused,
            paused_at: Some(Duration::from_millis(100)),
            ..held
        };
        let (_, _, ticks) = run(paused);
        assert!(
            !ticks[ticks.len() - 1],
            "a paused fade samples the same at every clock: {ticks:?}"
        );
    }

    /// Three nodes, the middle one carrying a compositor transform animation,
    /// so the leaf under it is a retained descendant that moves without ever
    /// being re-extracted.
    fn animated_subtree(store: &PresentationStore, now: Duration) -> UiScene {
        let mut scene = UiScene::new();
        scene.apply_delta(
            [
                node(1, None, &[2]),
                node(2, Some(1), &[3]),
                node(3, Some(2), &[]),
            ],
            [],
        );
        scene.apply_presentation(store, now, None);
        scene
    }

    /// Slide `target` down one scene unit per millisecond, so the time a tick
    /// names is also the y the subtree is at.
    fn slide_down(track: u64, target: u64, distance: f32) -> MotionTrack {
        transform_track(
            track,
            target,
            0,
            distance as u64,
            PaintTransform::default(),
            PaintTransform {
                f: distance,
                ..PaintTransform::default()
            },
        )
    }

    /// What answers for a viewport band too thin to hold the 80-unit nodes at
    /// rest, so its contents are only what the animation carried into it.
    fn band(scene: &UiScene, y: f32) -> Vec<crate::RenderOperation> {
        let band = crate::SceneRect {
            x: 0.0,
            y,
            width: 100.0,
            height: 20.0,
        };
        scene.visible_operations(band).expect("index")
    }

    fn everything(scene: &UiScene) -> Vec<crate::RenderOperation> {
        let all = crate::SceneRect {
            x: 0.0,
            y: 0.0,
            width: 10_000.0,
            height: 10_000.0,
        };
        scene.visible_operations(all).expect("index")
    }

    /// Whether the scroll fast path's shift is still the last thing to have
    /// touched these bounds — false as soon as anything re-derives them.
    fn translated(scene: &UiScene) -> bool {
        scene
            .derived_visibility()
            .expect("the index survives a scroll")
            .translated()
    }

    /// A compositor layer moves its own projection and every retained
    /// descendant's, and nothing around it is re-extracted — so the index gets
    /// no changed set to refresh from, and no delta to be audited by either.
    /// It still has to answer where the animation put the subtree: a bound
    /// left behind culls a subtree that is on screen, one left ahead draws one
    /// that is not, and a demote drops the whole animation at once.
    #[test]
    fn an_animated_layer_culls_its_subtree_where_the_animation_put_it() {
        let ms = Duration::from_millis;
        let mut store = PresentationStore::new();
        store.insert(
            slide_down(9, 2, 400.0),
            MotionValue::Transform(PaintTransform::default()),
        );

        // Derived while the subtree is near the top, then animated down into a
        // band it was never derived against.
        let mut scene = animated_subtree(&store, ms(16));
        let plan = scene.frame_plan().expect("plan");
        assert_eq!(everything(&scene).len(), 3);
        assert!(
            band(&scene, 150.0).is_empty(),
            "the band was meant to be empty before the animation reaches it"
        );
        scene.apply_presentation(&store, ms(116), None);
        assert!(
            Arc::ptr_eq(&plan, &scene.frame_plan().expect("plan")),
            "a presentation tick rebuilt the frame plan"
        );

        let arrived = animated_subtree(&store, ms(116));
        assert_eq!(
            band(&arrived, 150.0).len(),
            2,
            "the band was meant to hold the animated node and its leaf"
        );
        assert_eq!(
            band(&scene, 150.0),
            band(&arrived, 150.0),
            "a retained index culled the subtree where the animation left it"
        );
        assert_eq!(everything(&scene), everything(&arrived));

        // An ordinary repaint keeps the index and audits it against a fresh
        // build; mid-animation the two have to agree bit for bit.
        let mut repainted = node(3, Some(2), &[]);
        repainted.style = Arc::new(ComputedStyle {
            background: Some([0.9, 0.1, 0.1, 1.0]),
            ..ComputedStyle::default()
        });
        scene.apply_delta([repainted], []);
        assert!(
            scene.has_visibility_index(),
            "a repaint dropped the visibility index"
        );

        // Past the band: a bound the animation has left must stop answering.
        scene.apply_presentation(&store, ms(316), None);
        assert!(
            band(&scene, 150.0).is_empty(),
            "a retained index drew the subtree where the animation no longer is"
        );

        // A demote drops the presented transform in one step rather than
        // moving it, and the subtree snaps back to its logical box.
        scene.apply_presentation(&store, ms(600), None);
        scene.apply_presentation(&store, ms(600) + LAYER_DEMOTE_HOLD, None);
        assert!(
            scene.compositor_layer(id(2)).is_none(),
            "the layer was meant to demote once the animation ended"
        );
        assert_eq!(
            band(&scene, 0.0).len(),
            3,
            "a demoted layer left its subtree's bounds where the animation was"
        );
        assert!(band(&scene, 150.0).is_empty());
    }

    /// The refresh follows what a layer *presents*, not the fact that a layer
    /// changed at all: an overlay that only fades rewrites its layer every
    /// frame and moves no bound, and re-deriving the whole scene for it is the
    /// cost the retained index exists to avoid. Promoting and demoting do
    /// re-derive — they change *which* transform `resolved_local_transform`
    /// answers with, and a node under a closed 3D context is where those two
    /// are not the same projection at all — but hysteresis makes them once per
    /// animation rather than once per frame.
    #[test]
    fn the_bounds_refresh_follows_what_a_layer_presents() {
        let scrolled = |y: f32| {
            let mut container = node(1, None, &[2]);
            container.scroll_offset.y = y;
            container
        };
        // Derive the index and scroll it, so `translated` reads true until
        // something re-derives it again.
        let mark = |scene: &mut UiScene, y: f32| {
            everything(scene);
            scene.apply_delta([scrolled(y)], []);
            assert!(translated(scene), "the scroll fast path did not run");
        };
        let mut scene = UiScene::new();
        scene.apply_delta([scrolled(0.0), node(2, Some(1), &[])], []);
        // Opacity only: this layer carries the node's own logical transform,
        // so nothing below is caught by comparing transforms.
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(4, 1, 0, 400, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );

        mark(&mut scene, 10.0);
        scene.apply_presentation(&store, Duration::from_millis(16), None);
        assert!(
            scene.compositor_layer(id(1)).is_some(),
            "the fade did not promote a layer"
        );
        assert!(
            !translated(&scene),
            "a promote left the retained bounds alone"
        );

        mark(&mut scene, 20.0);
        for tick in [32, 48, 64] {
            scene.apply_presentation(&store, Duration::from_millis(tick), None);
            assert!(
                translated(&scene),
                "a steady fade re-derived every bound in the scene"
            );
        }

        // The same layer, now moving: that one does owe a re-derivation.
        store.insert(
            slide_down(5, 1, 400.0),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, Duration::from_millis(80), None);
        assert!(
            !translated(&scene),
            "a moving layer left the retained bounds where they were"
        );

        // And back off the layer, which is a move of its own.
        mark(&mut scene, 30.0);
        let gone = Duration::from_millis(500);
        scene.apply_presentation(&store, gone, None);
        assert!(
            !translated(&scene),
            "removing an opacity group refreshes its culling boundary immediately"
        );
        scene.apply_presentation(&store, gone + LAYER_DEMOTE_HOLD, None);
        assert!(
            scene.compositor_layer(id(1)).is_none(),
            "the layer did not demote"
        );
        assert!(
            !translated(&scene),
            "a demote left the retained bounds alone"
        );
    }

    /// `perspective` / `preserve-3d` on an ancestor fails the descendant's
    /// `matrix3d` closed — the engine refuses the projection rather than
    /// approximating it. A compositor layer must not be a way back in: the
    /// snapshot behind it is built from one node, with no view of the
    /// ancestors the rule is about, and a fade alone is enough to promote one.
    #[test]
    fn a_layer_does_not_reopen_a_closed_3d_context() {
        use nana_ui_core::{LayoutStyle, PaintMat4};
        let mut parent = node(1, None, &[2]);
        parent.source_style.layout = Arc::new(LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                preserve_3d: true,
                ..Default::default()
            }
            .into(),
            ..LayoutStyle::default()
        });
        let mut child = node(2, Some(1), &[]);
        child.source_style.layout = Arc::new(LayoutStyle {
            transforms: nana_ui_core::TransformStyle {
                transform_3d: Some(
                    PaintMat4::perspective(800.0)
                        .unwrap()
                        .then(PaintMat4::rotate_y(30_f32.to_radians())),
                ),
                ..Default::default()
            }
            .into(),
            ..LayoutStyle::default()
        });
        let mut scene = UiScene::new();
        scene.apply_delta([parent, child], []);
        let primitive = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
        let closed = scene.draw_primitive(primitive).unwrap().transform;
        assert_eq!(
            closed,
            AffineTransform::IDENTITY,
            "the closed context was meant to refuse the 3D transform outright"
        );

        // An opacity overlay, which carries no transform of its own.
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(11, 2, 0, 400, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, LAYER_PROMOTE_HOLD, None);
        assert!(
            scene.compositor_layer(id(2)).is_some(),
            "the fade did not promote a layer"
        );
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().transform,
            closed,
            "a promoted layer reopened a closed 3D context"
        );

        // And one that does carry a transform: refused on the CPU and on the
        // GPU, which applies the overlay in the node's place off these ids
        // alone and would otherwise put the projection back a frame later.
        let sliding = slide_down(12, 2, 400.0);
        let mut descriptors = MotionDescriptorStore::new();
        descriptors.bind(&sliding).expect("descriptor slot");
        store.insert(sliding, MotionValue::Transform(PaintTransform::default()));
        let moving = LAYER_PROMOTE_HOLD + Duration::from_millis(64);
        scene.apply_presentation(&store, moving, Some(&descriptors));
        let draw = scene.draw_primitive(primitive).expect("draw");
        assert!(
            draw.kind.evaluates_compositor_motion_on_gpu(),
            "this node was meant to be one the shader evaluates"
        );
        assert_eq!(
            draw.transform, closed,
            "a presented transform reopened a closed 3D context"
        );
        let encode = scene.compositor_paint_encode(
            draw.node,
            &draw.kind,
            draw.transform,
            draw.paint_opacity,
        );
        assert_eq!(
            encode.motion_ids.0, 0,
            "the shader was handed a transform the closed context refused"
        );
        assert_eq!(encode.transform, closed);

        // A sibling with no `matrix3d` of its own is refused nothing: the rule
        // is about this node's own 3D transform, not about the ancestor.
        let mut plain = node(3, Some(1), &[]);
        plain.source_style.layout = Arc::new(LayoutStyle::default());
        scene.apply_delta([plain], []);
        let sliding_plain = slide_down(13, 3, 400.0);
        descriptors.bind(&sliding_plain).expect("descriptor slot");
        store.insert(
            sliding_plain,
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, moving, Some(&descriptors));
        assert_ne!(
            scene.compositor_gpu_motion_ids(id(3)).0,
            0,
            "an ordinary node lost its GPU transform to the 3D rule"
        );
    }

    /// Final opacity of a primitive: its own paint opacity times the groups
    /// that composite it.
    fn effective_paint_opacity(scene: &UiScene, primitive: crate::PrimitiveId) -> f32 {
        let paint = scene.draw_primitive(primitive).unwrap().paint_opacity;
        scene
            .primitive_opacity_groups(scene.primitive(primitive).unwrap())
            .iter()
            .fold(paint, |opacity, group| opacity * group.opacity)
    }

    #[test]
    fn a_repaint_under_a_scaled_layer_keeps_the_presented_projection() {
        check_repainted_projection(1.0);
    }

    #[test]
    fn a_repaint_under_a_scaled_layer_keeps_the_presented_projection_on_an_opacity_tick() {
        check_repainted_projection(0.5);
    }

    #[test]
    fn a_repaint_without_layers_keeps_the_retained_fast_path() {
        let mut scene = UiScene::new();
        let mut painted = node(1, None, &[]);
        scene.apply_delta([painted.clone()], []);
        let primitive = crate::PrimitiveId {
            node: id(1),
            slot: 0,
        };
        let before = scene.draw_primitive(primitive).unwrap().transform;
        let projection_before = scene.derived_projection();
        Arc::make_mut(&mut painted.style).background = Some([0.8, 0.2, 0.3, 1.0]);
        scene.apply_delta([painted], []);
        assert_eq!(scene.draw_primitive(primitive).unwrap().transform, before);
        assert!(Arc::ptr_eq(&scene.derived_projection(), &projection_before));
    }

    /// A child repainted under its parent's scale layer, then an unrelated
    /// layout change that bumps the attribute epoch: the drawn transform and
    /// the visibility answer stay the presented ones throughout.
    fn check_repainted_projection(opacity_end: f32) {
        let mut scene = UiScene::new();
        let parent = node(1, None, &[2]);
        let mut child = node(2, Some(1), &[]);
        let mut other = node(3, None, &[]);
        other.layout.x = 400.0;
        // On the page, its local box is its page box.
        other.local_layout = other.layout;
        scene.apply_delta([parent, child.clone(), other.clone()], []);
        let scaled = PaintTransform {
            a: 0.94,
            d: 0.94,
            ..Default::default()
        };
        let mut store = PresentationStore::new();
        store.insert(
            transform_track(1, 1, 0, 400, scaled, scaled),
            MotionValue::Transform(scaled),
        );
        // The leaf fades, the parent only scales: an opacity group on the
        // parent would paint its whole content and hide a clipping error.
        store.insert(
            opacity_track(2, 2, 0, 400, 1.0, opacity_end),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::from_millis(16), None);
        let primitive = crate::PrimitiveId {
            node: id(2),
            slot: 0,
        };
        let presented = scene.draw_primitive(primitive).unwrap().transform;
        // Between the left edges before and after the scale.
        let viewport = crate::SceneRect {
            x: 0.0,
            y: 20.0,
            width: 1.0,
            height: 10.0,
        };
        let visible = scene.visible_operations(viewport).unwrap();
        assert!(visible.is_empty());
        let plan = scene.frame_plan().unwrap();
        Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
        scene.apply_delta([child], []);
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().transform,
            presented
        );
        assert_eq!(scene.visible_operations(viewport).unwrap(), visible);
        scene.apply_presentation(&store, Duration::from_millis(32), None);
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().transform,
            presented
        );
        other.layout.x += 20.0;
        other.local_layout = other.layout;
        scene.apply_delta([other], []);
        assert_eq!(
            scene.draw_primitive(primitive).unwrap().transform,
            presented
        );
        assert_eq!(scene.visible_operations(viewport).unwrap(), visible);
        assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
        scene.audit_retained_projection();
    }

    /// Before promotion the CPU presents the subtree; a repaint in that
    /// window still draws the current opacity and transform.
    #[test]
    fn a_repaint_pending_promotion_draws_the_current_opacity_and_transform() {
        let mut scene = UiScene::new();
        let parent = node(1, None, &[2]);
        let mut child = node(2, Some(1), &[]);
        scene.apply_delta([parent, child.clone()], []);
        let primitive = crate::PrimitiveId {
            node: id(2),
            slot: 0,
        };
        let mut store = PresentationStore::new();
        let scaled = PaintTransform {
            a: 0.9,
            d: 0.9,
            ..Default::default()
        };
        store.insert(
            opacity_track(1, 1, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        store.insert(
            transform_track(2, 1, 0, 100, scaled, PaintTransform::default()),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, Duration::ZERO, None);
        assert_eq!(scene.compositor_layer_count(), 0);
        let now = Duration::from_millis(8);
        scene.apply_presentation(&store, now, None);
        let MotionValue::Scalar(expected) = store
            .applied_value(
                MotionTargetId::new(1).unwrap(),
                AnimatableProperty::Opacity,
                now,
            )
            .unwrap()
        else {
            panic!("an opacity track samples a scalar")
        };
        let before = scene.draw_primitive(primitive).unwrap().transform;
        assert_eq!(effective_paint_opacity(&scene, primitive), expected);
        assert_eq!(scene.compositor_layer_count(), 0);
        Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
        scene.apply_delta([child], []);
        assert_eq!(scene.draw_primitive(primitive).unwrap().transform, before);
        assert_eq!(effective_paint_opacity(&scene, primitive), expected);
        scene.audit_retained_projection();
    }

    /// The fade keyed everything under the ancestor when it began, so a box
    /// repainting under it before it is a layer enters the order where it
    /// already is: the frame plan and the culling index hold what they held.
    #[test]
    fn a_repaint_pending_promotion_keeps_the_frame_plan_and_the_culling_index() {
        let mut scene = UiScene::new();
        let parent = node(1, None, &[2, 3]);
        let mut child = node(2, Some(1), &[]);
        scene.apply_delta([parent, child.clone(), node(3, Some(1), &[])], []);
        let mut store = PresentationStore::new();
        store.insert(
            opacity_track(1, 1, 0, 100, 0.0, 1.0),
            MotionValue::Scalar(1.0),
        );
        scene.apply_presentation(&store, Duration::ZERO, None);
        scene.apply_presentation(&store, Duration::from_millis(8), None);
        assert_eq!(scene.compositor_layer_count(), 0);
        let visible = everything(&scene);
        let plan = scene.frame_plan().unwrap();

        Arc::make_mut(&mut child.style).background = Some([0.8, 0.2, 0.3, 1.0]);
        scene.apply_delta([child], []);
        assert!(Arc::ptr_eq(&plan, &scene.frame_plan().unwrap()));
        assert!(scene.has_visibility_index());
        assert_eq!(everything(&scene), visible);
        scene.audit_retained_projection();
    }

    /// Where the shader draws a primitive's origin: the base the painter
    /// encodes, carrying the overlay only while its track applies at the
    /// GPU's clock, as `motion_compose_projective` does.
    fn gpu_drawn_y(
        scene: &UiScene,
        descriptors: &MotionDescriptorStore,
        node: StableNodeId,
    ) -> f32 {
        let primitive = crate::PrimitiveId { node, slot: 0 };
        let draw = scene.draw_primitive(primitive).expect("draw");
        let encode = scene.compositor_paint_encode(
            draw.node,
            &draw.kind,
            draw.transform,
            draw.paint_opacity,
        );
        let base = encode.transform;
        if encode.motion_ids.0 == 0 {
            return base.0[5];
        }
        let index = encode.motion_ids.0 - 1;
        let track = scene
            .compositor
            .layers
            .get(&node)
            .and_then(|layer| layer.bindings.iter().find(|binding| binding.index == index))
            .expect("the id is one of the layer's bindings")
            .track_id;
        match descriptors.evaluate_track(track, scene.motion_gpu_now()) {
            Some(sample) if sample.applies => match sample.value {
                MotionValue::Transform(value) => base.0[5] + value.f,
                _ => base.0[5],
            },
            _ => base.0[5],
        }
    }

    /// A triggered menu's presentation moves its hanging surface and leaves
    /// the trigger where layout put it. A box that becomes one while a track
    /// moves it, or stops being one, is drawn that way from the delta on:
    /// what it projects is derived again, though nothing about where it
    /// stands changed.
    #[test]
    fn a_box_that_turns_into_a_menu_while_it_slides_stops_sliding_its_trigger() {
        use nana_ui_runtime::scene_contract::{
            WidgetFloatingOverlay, WidgetFloatingOverlayKind, WidgetPaintOutput,
        };
        let slide = transform_track(
            7,
            1,
            0,
            100,
            PaintTransform::default(),
            PaintTransform {
                f: 100.0,
                ..PaintTransform::default()
            },
        );
        let host = |places: bool| {
            let mut host = node(1, None, &[]);
            host.compositor.bindings = vec![slide.id];
            host.widget_paint = Some(Arc::new(WidgetPaintOutput {
                floating_overlay: places.then_some(WidgetFloatingOverlay {
                    kind: WidgetFloatingOverlayKind::TriggeredSurface,
                    overlay_mount: nana_ui_core::OverlayMount::TopLayer,
                    trigger_content: None,
                }),
                ..nana_ui_runtime::scene_contract::WidgetPaintOutput::with_node_text()
            }));
            host
        };
        let mut store = PresentationStore::new();
        store.insert(
            slide.clone(),
            MotionValue::Transform(PaintTransform::default()),
        );
        let drawn_y = |scene: &UiScene| scene.draw_node_bounds(id(1)).expect("bounds").y;
        for starts in [true, false] {
            let mut scene = UiScene::new();
            scene.apply_delta([host(!starts)], []);
            scene.apply_presentation(&store, Duration::from_millis(50), None);
            let (slid, put) = if starts { (50.0, 0.0) } else { (0.0, 50.0) };
            assert!((drawn_y(&scene) - slid).abs() < 0.5, "starts: {starts}");

            scene.apply_delta([host(starts)], []);
            assert!(
                (drawn_y(&scene) - put).abs() < 0.5,
                "starts: {starts}, drawn at {}",
                drawn_y(&scene)
            );
        }
    }

    /// A node resting on a transform of its own (a highlight that slid to
    /// its place) keeps it once the slide ends, while the ended track is
    /// still bound: the shader, handed the slide's id, would draw the node
    /// at its parent's origin instead.
    #[test]
    fn an_ended_transition_leaves_the_node_on_its_own_transform_on_the_gpu() {
        let mut scene = UiScene::new();
        let mut accent = node(1, None, &[]);
        let rest = PaintTransform {
            f: 100.0,
            ..PaintTransform::default()
        };
        Arc::make_mut(&mut accent.source_style.layout)
            .transforms
            .transform = Some(rest);
        let slide = transform_track(7, 1, 0, 180, PaintTransform::default(), rest);
        // Extracted mid-slide, as the runtime does: the binding outlives the
        // slide until the node extracts again.
        accent.compositor.bindings = vec![slide.id];
        scene.apply_delta([accent], []);
        let mut descriptors = MotionDescriptorStore::new();
        descriptors.bind(&slide).expect("descriptor slot");
        let mut store = PresentationStore::new();
        store.insert(slide, MotionValue::Transform(PaintTransform::default()));

        scene.apply_presentation(&store, Duration::from_millis(90), Some(&descriptors));
        let midway = gpu_drawn_y(&scene, &descriptors, id(1));
        assert!(
            midway > 1.0 && midway < 99.0,
            "midway through the slide: {midway}"
        );

        for after in [180, 200, 260] {
            scene.apply_presentation(&store, Duration::from_millis(after), Some(&descriptors));
            let drawn = gpu_drawn_y(&scene, &descriptors, id(1));
            assert!(
                (drawn - 100.0).abs() < 0.5,
                "{after} ms: drawn at {drawn}, not on its own transform"
            );
        }
    }

    fn filter_track(
        track: u64,
        target: u64,
        duration_ms: u64,
        from: ColorFilter,
        to: ColorFilter,
    ) -> MotionTrack {
        let mut track = MotionTrack::transition(
            MotionTrackId::new(track).unwrap(),
            MotionTargetId::new(target).unwrap(),
            AnimatableProperty::Filter,
            MotionValue::Filter(from.into()),
            MotionValue::Filter(to.into()),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(duration_ms),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        );
        track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
        track
    }

    fn dimmed() -> ColorFilter {
        ColorFilter {
            brightness: 0.5,
            blur_radius: 4.0,
            ..ColorFilter::default()
        }
    }

    fn quad_filter(scene: &UiScene, node: u64) -> Option<ColorFilter> {
        scene
            .primitives()
            .find_map(|primitive| match &primitive.kind {
                crate::ScenePrimitiveKind::Quad { surface, .. } if primitive.node == id(node) => {
                    Some(surface.filter)
                }
                _ => None,
            })
            .flatten()
    }

    /// Issue #312: a group's filter is the compositor's sample at `now`. Each
    /// sample changes the group uniform only: no primitive is rebuilt, the
    /// logical style keeps no filter, and removing the track restores it.
    #[test]
    fn a_presented_filter_isolates_its_group_and_samples_without_rebuilding() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let mut store = PresentationStore::new();
        let track = filter_track(1, 1, 100, ColorFilter::default(), dimmed());
        store.insert(track, MotionValue::Filter(ColorFilter::default().into()));
        scene.apply_presentation(&store, Duration::ZERO, None);
        let revisions: Vec<_> = scene
            .primitives()
            .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
            .collect();
        let mut epoch = scene.presentation_revision();
        for ms in [8, 16, 50, 100, 140] {
            scene.apply_presentation(&store, Duration::from_millis(ms), None);
            let progress = (ms as f32 / 100.0).min(1.0);
            let groups = scene.opacity_groups(id(2));
            assert_eq!(groups.len(), 1, "{ms} ms");
            assert_eq!(groups[0].node, id(1));
            assert!((groups[0].filter.brightness - (1.0 - 0.5 * progress)).abs() < 1e-5);
            assert!((groups[0].filter.blur_radius - 4.0 * progress).abs() < 1e-5);
            assert_eq!(
                revisions,
                scene
                    .primitives()
                    .map(|p| (p.id, scene.draw_primitive(p.id).unwrap().revision))
                    .collect::<Vec<_>>(),
                "{ms} ms: a sample rebuilt primitives"
            );
            assert_eq!(scene.nodes[&id(1)].source_style.layout.paint.filter, None);
            if ms <= 100 {
                assert!(
                    scene.presentation_revision() > epoch,
                    "{ms} ms: uniform not new"
                );
            }
            epoch = scene.presentation_revision();
        }
        // The held end samples the same value: nothing left to tick.
        assert!(!scene.compositor_needs_tick());
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(400), None);
        assert!(scene.opacity_groups(id(2)).is_empty());
    }

    /// A leaf's own filter is baked into its quad at extraction. While a
    /// track presents the filter, the group composites the sample and the
    /// quad draws unfiltered, so the filter applies once.
    #[test]
    fn a_presented_filter_on_a_leaf_replaces_its_quads_own_filter() {
        let mut leaf = node(1, None, &[]);
        let mut style = (*leaf.source_style.layout).clone();
        style.paint.filter = Some(ColorFilter {
            brightness: 0.8,
            ..ColorFilter::default()
        });
        leaf.source_style.layout = Arc::new(style);
        let mut scene = UiScene::new();
        scene.apply_delta([leaf], []);
        assert_eq!(quad_filter(&scene, 1).map(|f| f.brightness), Some(0.8));
        assert!(scene.opacity_groups(id(1)).is_empty());

        let mut store = PresentationStore::new();
        let logical = ColorFilter {
            brightness: 0.8,
            ..ColorFilter::default()
        };
        store.insert(
            filter_track(1, 1, 100, logical, dimmed()),
            MotionValue::Filter(logical.into()),
        );
        scene.apply_presentation(&store, Duration::from_millis(50), None);
        assert_eq!(quad_filter(&scene, 1), None);
        let groups = scene.opacity_groups(id(1));
        assert_eq!(groups.len(), 1);
        assert!((groups[0].filter.brightness - 0.65).abs() < 1e-5);

        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(60), None);
        assert!(scene.opacity_groups(id(1)).is_empty());
        assert_eq!(quad_filter(&scene, 1).map(|f| f.brightness), Some(0.8));
    }

    /// Issue #324: a chain composites at most four non-identity filters. The
    /// fifth group keeps its opacity and its subtree but filters nothing,
    /// and groups that only fade do not count.
    #[test]
    fn a_fifth_filter_on_one_ancestor_chain_stays_identity() {
        let filtered = ColorFilter {
            brightness: 0.9,
            ..ColorFilter::default()
        };
        // 1 fades, 2 filters, 3 fades, 4–7 filter; 8 is the leaf.
        let nodes = (1..=8u64).map(|n| {
            let parent = (n > 1).then(|| n - 1);
            let children: Vec<u64> = if n < 8 { vec![n + 1] } else { vec![] };
            let mut extracted = node(n, parent, &children);
            let mut style = (*extracted.source_style.layout).clone();
            match n {
                1 | 3 => style.opacity = Some(0.5),
                2 | 4..=7 => {
                    style.paint.filter = Some(filtered);
                    if n == 7 {
                        style.opacity = Some(0.5);
                    }
                }
                _ => {}
            }
            extracted.source_style.layout = Arc::new(style);
            extracted
        });
        let mut scene = UiScene::new();
        scene.apply_delta(nodes.collect::<Vec<_>>(), []);
        let groups = scene.opacity_groups(id(8));
        let nodes: Vec<_> = groups.iter().map(|group| group.node.get()).collect();
        assert_eq!(nodes, [1, 2, 3, 4, 5, 6, 7], "every group stays");
        let filtering: Vec<_> = groups
            .iter()
            .filter(|group| !group.filter.is_identity())
            .map(|group| group.node.get())
            .collect();
        assert_eq!(filtering, [2, 4, 5, 6]);
        assert_eq!(groups[6].opacity, 0.5, "the fifth keeps its own opacity");
        assert!(groups[0].filter.is_identity() && groups[2].filter.is_identity());
        // Asked again (per primitive, per frame), it is reported once.
        assert!(scene.filter_depth_reported.lock().unwrap().contains(&id(7)));
        let _ = scene.opacity_groups(id(8));
        assert_eq!(scene.filter_depth_reported.lock().unwrap().len(), 1);
    }

    fn shuttered(shutter: f32) -> ExtractedNode {
        let mut leaf = node(1, None, &[]);
        let mut style = (*leaf.source_style.layout).clone();
        style.paint.motion_shutter = shutter;
        leaf.source_style.layout = Arc::new(style);
        leaf
    }

    fn streak_at(shutter: f32, track: MotionTrack, interval_ms: u64, now_ms: u64) -> [f32; 2] {
        let mut scene = UiScene::new();
        scene.apply_delta([shuttered(shutter)], []);
        scene.set_presentation_frame_interval(Duration::from_millis(interval_ms));
        let mut store = PresentationStore::new();
        store.insert(track, MotionValue::Transform(PaintTransform::default()));
        scene.apply_presentation(&store, Duration::from_millis(now_ms), None);
        let groups = scene.opacity_groups(id(1));
        groups
            .last()
            .map_or([0.0, 0.0], |group| group.motion_streak)
    }

    fn slide(duration_ms: u64, to_x: f32) -> MotionTrack {
        let mut track = transform_track(
            1,
            1,
            0,
            duration_ms,
            PaintTransform::default(),
            PaintTransform {
                e: to_x,
                ..PaintTransform::default()
            },
        );
        track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
        track
    }

    /// Issue #323: the streak is the group's own transform velocity at `now`
    /// times the exposure, which is at most one frame interval; a cut has no
    /// velocity, and a streak longer than 64 px is cut to 64.
    #[test]
    fn a_shutter_streak_follows_velocity_and_stays_bounded() {
        // 200 px/s for a 100 ms frame: 20 px, pointing back where it came from.
        let streak = streak_at(1.0, slide(1_000, 200.0), 100, 500);
        assert!(
            (streak[0] + 20.0).abs() < 0.05 && streak[1].abs() < 1e-3,
            "{streak:?}"
        );
        // Half a shutter, half the streak; past 1, one frame interval.
        let half = streak_at(0.5, slide(1_000, 200.0), 100, 500);
        assert!((half[0] + 10.0).abs() < 0.05, "{half:?}");
        assert_eq!(streak_at(5.0, slide(1_000, 200.0), 100, 500), streak);
        // A closed shutter has no streak, and no group for it.
        assert_eq!(streak_at(0.0, slide(1_000, 200.0), 100, 500), [0.0, 0.0]);
        // A hard cut moves 500 px in no time: velocity 0, no streak.
        assert_eq!(streak_at(1.0, slide(0, 500.0), 100, 50), [0.0, 0.0]);
        // 10 000 px/s would streak 1 000 px: cut to 64.
        let fast = streak_at(1.0, slide(1_000, 10_000.0), 100, 500);
        assert!((fast[0].hypot(fast[1]) - nana_ui_core::MAX_MOTION_STREAK).abs() < 0.05);
    }

    /// An open shutter isolates its node while a transform applies, and
    /// changes nothing the hit index or layout reads.
    #[test]
    fn an_open_shutter_changes_paint_only() {
        let mut scene = UiScene::new();
        scene.apply_delta([shuttered(1.0)], []);
        let mut store = PresentationStore::new();
        store.insert(
            slide(1_000, 200.0),
            MotionValue::Transform(PaintTransform::default()),
        );
        scene.apply_presentation(&store, Duration::from_millis(500), None);
        assert_eq!(scene.opacity_groups(id(1)).len(), 1);
        assert_eq!(scene.nodes[&id(1)].layout.x, 0.0, "the box is not moved");
        scene.apply_presentation(&PresentationStore::new(), Duration::from_millis(600), None);
        assert!(scene.opacity_groups(id(1)).is_empty());
    }

    #[test]
    fn derived_visibility_shares_arc_and_pure_paint_delta_keeps_the_tables() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let _ = scene
            .visible_operations(crate::SceneRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            })
            .expect("visibility index");
        let vis_a = scene.derived_visibility().expect("visibility arc");
        let vis_b = scene.derived_visibility().expect("visibility arc");
        assert!(Arc::ptr_eq(&vis_a, &vis_b));
        drop(vis_a);
        drop(vis_b);

        let mark = scene.change_mark();
        let proj_before = scene.derived_projection();

        let mut recolored = node(2, Some(1), &[]);
        Arc::make_mut(&mut recolored.style).background = Some([0.9, 0.1, 0.2, 1.0]);
        scene.apply_delta([recolored], []);

        // Drawn anew, with nothing said that the tables read.
        let told = scene.change_mark().changes_since(&mark);
        assert!(told.intersects(crate::SceneChanges::DRAWN));
        assert!(
            !told
                .set()
                .intersects(super::super::change::reads::PROJECTION_TABLES),
            "{:?}",
            told.set()
        );
        assert!(Arc::ptr_eq(&proj_before, &scene.derived_projection()));
    }

    #[test]
    fn group_membership_change_is_published_once_and_rebuilds_consistent_visibility() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[2]), node(2, Some(1), &[])], []);
        let _ = scene
            .visible_operations(crate::SceneRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            })
            .expect("visibility index");
        let published = super::super::change::ChangeSet::PRESENTED
            .or(super::super::change::ChangeSet::PRESENTED_PROJECTION);
        let before = (scene.change_revision(), scene.change_mark());
        #[allow(deprecated)]
        let pair = scene.projection_revision();

        let mut track = MotionTrack::transition(
            nana_ui_core::motion::MotionTrackId::new(9).unwrap(),
            nana_ui_core::motion::MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
            MotionValue::Scalar(1.0),
            MotionValue::Scalar(0.5),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        );
        track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
        let mut store = PresentationStore::new();
        store.insert(track, MotionValue::Scalar(1.0));

        // Crossing promotion hold while changing opacity group membership.
        scene.apply_presentation(&store, Duration::from_millis(0), None);
        let pending = (scene.change_revision(), scene.change_mark());
        assert_eq!(pending.0, before.0 + 1);
        assert_eq!(pending.1.changes_since(&before.1).set(), published);
        // The accessor kept from before says it in its second half.
        #[allow(deprecated)]
        let presented = scene.projection_revision();
        assert_eq!(presented.0, pair.0);
        assert!(presented.1 > pair.1);

        scene.apply_presentation(&store, Duration::from_millis(16), None);
        assert_eq!(scene.change_revision(), pending.0 + 1);
        assert_eq!(
            scene.change_mark().changes_since(&pending.1).set(),
            published
        );
        let vis = scene.derived_visibility().expect("visibility retained");
        assert_eq!(
            vis.visible(crate::SceneRect {
                x: 0.0,
                y: 0.0,
                width: 200.0,
                height: 200.0,
            })
            .len(),
            2
        );
    }

    #[test]
    fn compositor_needs_presentation_detects_backward_seek_past_forwards_end() {
        let mut scene = UiScene::new();
        scene.apply_delta([node(1, None, &[])], []);

        let mut track = opacity_track(11, 1, 0, 100, 0.0, 1.0);
        track.playback.fill_mode = nana_ui_core::motion::AnimationFillMode::Forwards;
        let mut store = PresentationStore::new();
        store.insert(track, MotionValue::Scalar(0.0));

        // Sample past t_end so `Forwards` completes at t = 120 ms.
        scene.apply_presentation(&store, Duration::from_millis(120), None);
        assert!(
            !scene.compositor_needs_presentation(&store, Duration::from_millis(120), None),
            "at same timestamp past Forwards t_end, no presentation update is needed"
        );
        // Seeking backward to t = 50 ms must report `true` even though no track is actively running at t=120.
        assert!(
            scene.compositor_needs_presentation(&store, Duration::from_millis(50), None),
            "backward seek must trigger apply_presentation so scene returns to t = 50 ms sample"
        );
    }

    #[test]
    fn fill_mode_none_and_backwards_advance_past_end_and_demote() {
        use nana_ui_core::motion::{AnimationFillMode, MotionDescriptorStore};

        for fill_mode in [AnimationFillMode::None, AnimationFillMode::Backwards] {
            for duration_ms in [100u64, 0u64] {
                // 1) PresentationStore path
                let mut scene = UiScene::new();
                scene.apply_delta([node(1, None, &[])], []);
                let mut track = opacity_track(12, 1, 0, duration_ms, 0.25, 0.75);
                track.playback.fill_mode = fill_mode;
                let mut store = PresentationStore::new();
                store.insert(track.clone(), MotionValue::Scalar(0.25));

                let end = Duration::from_millis(duration_ms);
                scene.apply_presentation(&store, end, None);
                assert!(
                    (scene.compositor_paint_opacity(id(1), 1.0) - 0.75).abs() < 1e-4,
                    "at now == end, overlay applies ({fill_mode:?}, {duration_ms}ms)"
                );
                assert!(
                    scene.compositor_needs_tick(),
                    "at now == end, non-forwards track must stay live so now > end clears it ({fill_mode:?}, {duration_ms}ms)"
                );
                assert!(scene.compositor_needs_presentation(
                    &store,
                    end + Duration::from_millis(1),
                    None
                ));

                // Advance past end -> overlay clears and layer demotes.
                scene.apply_presentation(&store, end + Duration::from_millis(1), None);
                assert!(
                    (scene.compositor_paint_opacity(id(1), 1.0) - 1.0).abs() < 1e-4,
                    "after now > end, overlay must clear to base opacity ({fill_mode:?}, {duration_ms}ms)"
                );
                scene.apply_presentation(
                    &store,
                    end + Duration::from_millis(1) + LAYER_DEMOTE_HOLD,
                    None,
                );
                assert!(
                    scene.compositor_layer(id(1)).is_none(),
                    "layer must demote after now > end ({fill_mode:?}, {duration_ms}ms)"
                );
                assert!(!scene.compositor_needs_tick());

                // 2) MotionDescriptorStore path (extracted bindings without store overlay)
                let mut desc_scene = UiScene::new();
                let mut n = node(1, None, &[]);
                n.compositor.bindings.push(track.id);
                desc_scene.apply_delta([n], []);
                let mut descriptors = MotionDescriptorStore::new();
                descriptors.bind(&track).unwrap();
                desc_scene.request_compositor_layer(id(1));
                let empty_store = PresentationStore::new();
                // Settle promotion hold before testing `now == end` and `now > end` for non-zero tracks,
                // and verify `motion_live` directly for both 100ms and 0ms tracks.
                desc_scene.apply_presentation(&empty_store, Duration::ZERO, Some(&descriptors));
                if duration_ms >= 20 {
                    desc_scene.apply_presentation(
                        &empty_store,
                        LAYER_PROMOTE_HOLD,
                        Some(&descriptors),
                    );
                }

                desc_scene.apply_presentation(&empty_store, end, Some(&descriptors));
                assert!(
                    desc_scene.compositor.motion_live,
                    "descriptor path at now == end must keep motion_live true ({fill_mode:?}, {duration_ms}ms)"
                );
                assert!(desc_scene.compositor_needs_tick());
                desc_scene.apply_presentation(
                    &empty_store,
                    end + Duration::from_millis(1),
                    Some(&descriptors),
                );
                assert_eq!(
                    desc_scene.gpu_motion_id_for(id(1), 1),
                    0,
                    "descriptor binding must drop gpu id once now > end ({fill_mode:?}, {duration_ms}ms)"
                );
                assert!(
                    !desc_scene.compositor.motion_live,
                    "descriptor path after now > end must clear motion_live ({fill_mode:?}, {duration_ms}ms)"
                );
            }
        }

        // Settled Spring track with default FillMode::None must NOT stay live forever.
        let mut spring_scene = UiScene::new();
        spring_scene.apply_delta([node(1, None, &[])], []);
        let mut spring = MotionTrack::transition(
            MotionTrackId::new(99).unwrap(),
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
            MotionValue::Scalar(0.0),
            MotionValue::Scalar(1.0),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(16),
                Duration::from_millis(16),
            ),
            MotionCurve::Spring(nana_ui_core::motion::SpringParams::new(170.0, 26.0, 1.0)),
            AnimationPlayback::default(),
        );
        spring.playback.fill_mode = AnimationFillMode::None;
        let mut store = PresentationStore::new();
        store.insert(spring, MotionValue::Scalar(0.0));
        spring_scene.apply_presentation(&store, Duration::from_secs(10), None);
        assert!(
            !spring_scene.compositor_needs_tick(),
            "settled physics curve must stop ticking even with FillMode::None"
        );
    }

    #[test]
    fn backward_seek_with_live_glyph_or_gpu_payload_bumps_presentation_epoch_and_invalidates_damage()
     {
        // 1) glyph_live
        let mut glyph_scene = UiScene::new();
        glyph_scene.apply_delta([node(1, None, &[])], []);
        glyph_scene
            .glyph_live
            .insert(id(1), Some(Duration::from_millis(200)));
        let store = PresentationStore::new();
        glyph_scene.apply_presentation(&store, Duration::from_millis(500), None);
        let epoch_at_500 = glyph_scene.presentation_revision();
        let dmg_rev_at_500 = glyph_scene.damage_revision();

        glyph_scene.apply_presentation(&store, Duration::from_millis(100), None);
        assert!(
            glyph_scene.presentation_revision() > epoch_at_500,
            "backward seek onto active glyph_live must bump presentation_epoch"
        );
        assert_eq!(
            glyph_scene.damage_since(glyph_scene.scene_stream_id(), dmg_rev_at_500),
            None,
            "backward seek onto active glyph_live must invalidate_full damage_history"
        );

        // 2) gpu_payload_live
        let mut payload_scene = UiScene::new();
        payload_scene.apply_delta([node(1, None, &[])], []);
        payload_scene
            .gpu_payload_live
            .insert(id(1), Duration::from_millis(200));
        payload_scene.apply_presentation(&store, Duration::from_millis(500), None);
        let payload_epoch = payload_scene.presentation_revision();
        let payload_dmg_rev = payload_scene.damage_revision();

        payload_scene.apply_presentation(&store, Duration::from_millis(100), None);
        assert!(
            payload_scene.presentation_revision() > payload_epoch,
            "backward seek onto active gpu_payload_live must bump presentation_epoch"
        );
        assert_eq!(
            payload_scene.damage_since(payload_scene.scene_stream_id(), payload_dmg_rev),
            None,
            "backward seek onto active gpu_payload_live must invalidate_full damage_history"
        );
    }

    #[test]
    fn settled_forwards_opacity_drops_gpu_motion_and_identity_group() {
        use nana_ui_core::motion::AnimationFillMode;
        use nana_ui_runtime::{AnimationId, AnimationSpec, DocumentId, MutationQueue, UiWorld};

        let check = |target_opacity: f32, expect_identity: bool| {
            let parent = id(1);
            let child = id(2);
            let mut world = UiWorld::new();
            let mut queue = MutationQueue::new();
            queue.create(parent, DocumentId::new(1).unwrap(), NodeKind::Document);
            queue.create(
                child,
                DocumentId::new(1).unwrap(),
                NodeKind::Element { tag: "div".into() },
            );
            queue.insert(parent, child, None);
            let mut spec = AnimationSpec::new(
                AnimationId::new(1).unwrap(),
                parent,
                Duration::ZERO,
                Duration::from_millis(200),
                Duration::from_millis(16),
                Easing::Linear,
            )
            .with_property(AnimatableProperty::Opacity)
            .with_range(
                MotionValue::Scalar(0.0),
                MotionTo::Value(MotionValue::Scalar(target_opacity)),
            );
            spec.playback.fill_mode = AnimationFillMode::Forwards;
            queue.start_animation(spec);
            world.commit(queue).unwrap();
            world.advance_animations(Duration::ZERO);

            let mut scene = UiScene::new();
            scene.apply_delta(world.extract_nodes(&[parent, child]), []);
            scene.apply_presentation(
                world.presentation_store(),
                Duration::from_millis(100),
                Some(world.motion_descriptors()),
            );
            assert!(scene.compositor_gpu_motion_active());
            let running_groups = scene.opacity_groups(child);
            assert_eq!(running_groups.len(), 1);
            assert_ne!(running_groups[0].opacity_motion_id, 0);
            assert!(!running_groups[0].is_identity());

            world.advance_animations(Duration::from_millis(200));
            scene.apply_presentation(
                world.presentation_store(),
                Duration::from_millis(200),
                Some(world.motion_descriptors()),
            );
            assert!(
                !scene.compositor_gpu_motion_active(),
                "settled forwards opacity must stop GPU motion"
            );
            let settled_groups = scene.opacity_groups(child);
            assert_eq!(settled_groups.len(), 1);
            assert_eq!(settled_groups[0].opacity_motion_id, 0);
            assert!(
                (settled_groups[0].opacity - target_opacity).abs() < 1e-5,
                "expected settled opacity {target_opacity}, got {}",
                settled_groups[0].opacity
            );
            assert_eq!(settled_groups[0].is_identity(), expect_identity);
        };

        check(1.0, true);
        check(0.5, false);
    }

    /// A store that binds a track again, under the id and in the slot it
    /// had, as a track of another property: the layer's binding is the one
    /// it was, and the slot it names now samples something else. The
    /// motion ids the scene answers are the ones a scene derived afresh
    /// answers, and the frame is another to a painter.
    #[test]
    fn a_track_bound_again_as_another_property_is_presented_from_its_slot_as_that() {
        let mut scene = UiScene::new();
        let mut host = node(1, None, &[]);
        let slide = transform_track(
            7,
            1,
            0,
            180,
            PaintTransform::default(),
            PaintTransform {
                f: 100.0,
                ..PaintTransform::default()
            },
        );
        host.compositor.bindings = vec![slide.id];
        scene.apply_delta([host], []);
        let mut descriptors = MotionDescriptorStore::new();
        descriptors.bind(&slide).expect("descriptor slot");
        scene.request_compositor_layer(id(1));
        let store = PresentationStore::new();
        scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        let bound = scene.compositor_layer(id(1)).unwrap().bindings.clone();
        assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
        let epochs = (
            scene.presentation_revision(),
            scene.change_stamp(crate::SceneChanges::PROJECTION),
        );

        descriptors
            .bind(&opacity_track(7, 1, 0, 180, 0.0, 1.0))
            .expect("the slot it had");
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        assert_eq!(scene.compositor_layer(id(1)).unwrap().bindings, bound);
        assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (0, 1));
        assert_ne!(scene.presentation_revision(), epochs.0);
        assert_ne!(
            scene.change_stamp(crate::SceneChanges::PROJECTION),
            epochs.1
        );
        let _ = scene.take_derived();
        assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (0, 1));

        // The same store again, as it is: nothing is presented anew.
        let epochs = (
            scene.presentation_revision(),
            scene.change_stamp(crate::SceneChanges::PROJECTION),
        );
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        assert_eq!(
            (
                scene.presentation_revision(),
                scene.change_stamp(crate::SceneChanges::PROJECTION)
            ),
            epochs
        );
    }

    /// A store packed again because another track was bound in it, and
    /// again because that one was freed, with the layer's own track in the
    /// slot it had as the property it was: the scene holds another pack,
    /// and what it derived from the one before says the same of this one.
    /// Nothing is presented anew and the projection tables are the ones
    /// held.
    #[test]
    fn a_pack_made_again_with_a_layers_track_where_it_was_presents_nothing_anew() {
        let mut scene = UiScene::new();
        let mut host = node(1, None, &[]);
        let slide = transform_track(
            7,
            1,
            0,
            180,
            PaintTransform::default(),
            PaintTransform {
                f: 100.0,
                ..PaintTransform::default()
            },
        );
        host.compositor.bindings = vec![slide.id];
        scene.apply_delta([host], []);
        let mut descriptors = MotionDescriptorStore::new();
        descriptors.bind(&slide).expect("descriptor slot");
        scene.request_compositor_layer(id(1));
        let store = PresentationStore::new();
        scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        let bound = scene.compositor_layer(id(1)).unwrap().bindings.clone();
        assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
        let tables = scene.derived_projection();
        let epochs = (
            scene.presentation_revision(),
            scene.change_stamp(crate::SceneChanges::PROJECTION),
        );

        // A track of a target the scene holds no layer for.
        let other = opacity_track(8, 2, 0, 180, 0.0, 1.0);
        let handle = descriptors.bind(&other).expect("another slot");
        let mut packs = vec![scene.compositor.gpu.structure_epoch];
        for freed in [false, true] {
            if freed {
                assert!(descriptors.cancel_handle(handle));
            }
            scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
            packs.push(scene.compositor.gpu.structure_epoch);
            assert_eq!(scene.compositor_layer(id(1)).unwrap().bindings, bound);
            assert_eq!(scene.compositor_gpu_motion_ids(id(1)), (1, 0));
            assert_eq!(
                (
                    scene.presentation_revision(),
                    scene.change_stamp(crate::SceneChanges::PROJECTION)
                ),
                epochs
            );
            assert!(Arc::ptr_eq(&tables, &scene.derived_projection()));
        }
        // The pack the scene holds was made again each time.
        assert!(packs[0] != packs[1] && packs[1] != packs[2]);
    }

    #[test]
    fn clip_rect_morph_promotes_with_zero_projection_rebuild_on_steady_frames() {
        let mut scene = UiScene::new();
        let mut container = node(1, None, &[2]);
        {
            let layout = Arc::make_mut(&mut container.source_style.layout);
            layout.overflow_x = nana_ui_core::OverflowSpec::Hidden;
            layout.overflow_y = nana_ui_core::OverflowSpec::Hidden;
        }
        container.layout = LayoutBox {
            x: 10.0,
            y: 10.0,
            width: 100.0,
            height: 32.0,
        };
        let mut child = node(2, Some(1), &[]);
        child.layout = LayoutBox {
            x: 20.0,
            y: 20.0,
            width: 100.0,
            height: 40.0,
        };
        scene.apply_delta([container, child], []);

        let from = ClipRectValue::uniform(0.0, 0.0, 300.0, 120.0, 20.0);
        let to = ClipRectValue::uniform(0.0, 0.0, 100.0, 32.0, 16.0);
        let mut store = PresentationStore::new();
        let mut descriptors = MotionDescriptorStore::new();
        let track = MotionTrack::transition(
            MotionTrackId::new(91).unwrap(),
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Clip,
            MotionValue::Clip(from),
            MotionValue::Clip(to),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(200),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback {
                fill_mode: nana_ui_core::motion::AnimationFillMode::Backwards,
                ..Default::default()
            },
        );
        descriptors.bind(&track).expect("bind clip descriptor");
        store.insert(track.clone(), MotionValue::Clip(to));

        // Pre-promotion frame (`t = 0`): CPU fallback `clip_bounds` and CPU clip region,
        // and resting `overflow: hidden` static clip (`100x32`) must be suppressed.
        scene.apply_presentation(&store, Duration::ZERO, Some(&descriptors));
        let pre_quad = scene
            .primitives()
            .find(|p| p.node == id(1) && matches!(p.kind, crate::ScenePrimitiveKind::Quad { .. }))
            .cloned()
            .unwrap();
        let pre_encode = scene.compositor_paint_encode(
            pre_quad.node,
            &pre_quad.kind,
            pre_quad.transform,
            pre_quad.opacity,
        );
        assert_eq!(pre_encode.bounds_motion_id, 0);
        assert_eq!(pre_encode.clip_bounds, Some(from));
        let pre_child_id = scene.primitives().find(|p| p.node == id(2)).unwrap().id;
        let pre_child_draw = scene.draw_primitive(pre_child_id).unwrap();
        assert!(
            pre_child_draw
                .clips
                .iter()
                .any(|c| c.motion_id == 0 && (c.bounds.width - 300.0).abs() < 1e-3),
            "pre-promotion descendant must inherit CPU fallback ClipRegion"
        );
        assert!(
            !pre_child_draw
                .clips
                .iter()
                .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
            "static resting overflow_clip_region must be suppressed during active ClipRect morph"
        );

        // Promotion frame (`t = 20ms >= LAYER_PROMOTE_HOLD`): GPU descriptor id assigned.
        scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
        let post_encode = scene.compositor_paint_encode(
            pre_quad.node,
            &pre_quad.kind,
            pre_quad.transform,
            pre_quad.opacity,
        );
        assert_ne!(post_encode.bounds_motion_id, 0);
        assert_eq!(post_encode.clip_bounds, None);
        let post_child = scene
            .primitives()
            .find(|p| p.node == id(2))
            .cloned()
            .unwrap();
        let post_child_draw = scene.draw_primitive(post_child.id).unwrap();
        assert!(
            post_child_draw
                .clips
                .iter()
                .any(|c| c.motion_id == post_encode.bounds_motion_id),
            "promoted descendant must carry container's GPU clip motion_id"
        );
        assert!(
            !post_child_draw
                .clips
                .iter()
                .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
            "static resting overflow_clip_region must remain suppressed while GPU clip morph is active"
        );

        // Steady mid-animation frames must NOT invalidate projection tables.
        let tables = scene.derived_projection();
        let epochs = (
            scene.presentation_revision(),
            scene.change_stamp(crate::SceneChanges::PROJECTION),
        );
        for ms in [36, 52, 84, 120] {
            scene.apply_presentation(&store, Duration::from_millis(ms), Some(&descriptors));
            assert_eq!(
                (
                    scene.presentation_revision(),
                    scene.change_stamp(crate::SceneChanges::PROJECTION)
                ),
                epochs,
                "steady GPU clip morph frame at {ms}ms must not restart presentation"
            );
            assert!(Arc::ptr_eq(&tables, &scene.derived_projection()));
        }

        // After completion + demotion hold, static `overflow: hidden` clip resumes.
        store = PresentationStore::new();
        scene.apply_presentation(&store, Duration::from_millis(220), Some(&descriptors));
        scene.apply_presentation(&store, Duration::from_millis(450), Some(&descriptors));
        let done_child = scene.primitives().find(|p| p.node == id(2)).unwrap();
        let done_child_draw = scene.draw_primitive(done_child.id).unwrap();
        assert!(
            done_child_draw
                .clips
                .iter()
                .any(|c| c.motion_id == 0 && (c.bounds.width - 100.0).abs() < 1e-3),
            "static overflow_clip_region must resume once ClipRect morph finishes and demotes"
        );

        // Legacy scalar `AnimatableProperty::Clip` stays excluded from GPU clip_bounds.
        let scalar_track = MotionTrack::transition(
            MotionTrackId::new(92).unwrap(),
            MotionTargetId::new(2).unwrap(),
            AnimatableProperty::Clip,
            MotionValue::Scalar(0.0),
            MotionValue::Scalar(1.0),
            MotionTiming::new(
                Duration::ZERO,
                Duration::from_millis(100),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            AnimationPlayback::default(),
        );
        descriptors.bind(&scalar_track).expect("bind scalar clip");
        store.insert(scalar_track, MotionValue::Scalar(1.0));
        scene.apply_presentation(&store, Duration::from_millis(20), Some(&descriptors));
        scene.apply_presentation(&store, Duration::from_millis(40), Some(&descriptors));
        let child_encode = scene.compositor_paint_encode(
            post_child.node,
            &post_child.kind,
            post_child.transform,
            post_child.opacity,
        );
        assert_eq!(child_encode.bounds_motion_id, 0);
        assert_eq!(child_encode.clip_bounds, None);
    }
}
