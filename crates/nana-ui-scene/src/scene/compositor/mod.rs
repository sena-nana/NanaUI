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
use nana_ui_scene_ir::{NodeMap, NodeSet, StableNodeId};

use super::{AffineTransform, SceneNodeMeta, UiScene, local_opacity, node_scene_transform};
use sample::{
    LayerSnapshot, layer_snapshot, presentation_pivot, sample_changes_after, track_changes_after,
};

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

    /// Whether a layer, or one about to be, is `node`'s.
    pub(super) fn presents(&self, node: StableNodeId) -> bool {
        self.layers.contains_key(&node) || self.pending.contains_key(&node)
    }

    pub(super) fn has_presentation(&self) -> bool {
        !self.layers.is_empty() || !self.pending.is_empty()
    }
}

mod gpu_pack;
mod lifecycle;
mod sample;
mod telemetry;

#[cfg(test)]
mod tests;
