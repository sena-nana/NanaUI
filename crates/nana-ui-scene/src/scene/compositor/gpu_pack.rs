//! GPU motion descriptor packing and per-node GPU encoding helpers.

use super::*;
use crate::scene;

impl CompositorRegistry {
    /// Packs the store's descriptors again if it has others, and says
    /// whether a slot a layer is bound to then holds another descriptor
    /// for it ([`Self::pack_again`]).
    pub(super) fn sync_gpu_pack(&mut self, store: &MotionDescriptorStore, now: Duration) -> bool {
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
    /// Handle indices for the GPU storage buffer (`0` = none). Shader
    /// evaluate looks up [`Self::motion_gpu_descriptors`]. Transform ids are
    /// only the node's own layer so the painter can strip that overlay without
    /// double-applying ancestor presentation. Opacity walks ancestors.
    pub fn compositor_gpu_motion_ids(&self, node: StableNodeId) -> (u32, u32) {
        if !self.compositor.has_presentation() {
            return (0, 0);
        }
        let tables = self.derived_projection();
        let vn = scene::VisualNode::Node(node);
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
        let transform_id = tables.gpu_transform_id(scene::VisualNode::Node(node));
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
            tables.gpu_opacity(scene::VisualNode::Node(node)),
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
        kind: &scene::ScenePrimitiveKind,
        composed: AffineTransform,
        paint_opacity: f32,
    ) -> CompositorPaintEncode {
        self.paint_encode(
            scene::VisualNode::Node(node),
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
        primitive: &scene::ScenePrimitive,
        composed: AffineTransform,
        paint_opacity: f32,
    ) -> CompositorPaintEncode {
        let vn = scene::primitive_visual_node(&self.nodes, primitive);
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
        vn: scene::VisualNode,
        kind: &scene::ScenePrimitiveKind,
        composed: AffineTransform,
        paint_opacity: f32,
        own_opacity: bool,
    ) -> CompositorPaintEncode {
        if kind.evaluates_compositor_motion_on_gpu() && self.compositor.has_presentation() {
            let tables = self.derived_projection();
            let gpu_opacity = self.gpu_opacity_for(&tables, vn, own_opacity);
            let motion_ids = (tables.gpu_transform_id(vn), gpu_opacity.0);
            let (transform, transform_origin) = match vn {
                scene::VisualNode::Node(node) if motion_ids.0 != 0 => {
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
                scene::VisualNode::Node(node)
                    if matches!(kind, scene::ScenePrimitiveKind::Quad { .. }) =>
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
                scene::VisualNode::Node(node)
                    if self.compositor.has_presentation()
                        && matches!(kind, scene::ScenePrimitiveKind::Quad { .. }) =>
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

    pub(in crate::scene) fn gpu_motion_id_for(&self, node: StableNodeId, property: u32) -> u32 {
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
    pub(in crate::scene) fn gpu_clip_motion_id(&self, node: StableNodeId) -> u32 {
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
