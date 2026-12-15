//! CPU sampling and composition helpers for compositor transforms and opacity.

use super::*;
use crate::scene;

impl UiScene {
    pub(in crate::scene) fn resolved_local_transform_at(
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

    pub(in crate::scene) fn resolved_page_transform_at(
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
            .filter(|_| !scene::SceneTraits::has(node, scene::SceneTraits::SPLITS_CHILDREN))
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

    pub(in crate::scene) fn hanging_transform_with(
        &self,
        menu: StableNodeId,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> Option<AffineTransform> {
        let node = self
            .nodes
            .get(&menu)
            .filter(|node| scene::SceneTraits::has(node, scene::SceneTraits::SPLITS_CHILDREN))?;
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
                let [x, y] = scene::placement::placed_origin_uncached(&self.nodes, node);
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

    pub(in crate::scene) fn hanging_branch_transform_with(
        &self,
        fixed: &ExtractedNode,
        precomputed: Option<(&NodeMap<usize>, &[[f32; 2]])>,
    ) -> AffineTransform {
        fixed
            .parent
            .and_then(|parent| self.nodes.get(&parent))
            .filter(|menu| !scene::is_trigger_content(menu, fixed.id))
            .and_then(|menu| self.hanging_transform_with(menu.id, precomputed))
            .unwrap_or(AffineTransform::IDENTITY)
    }

    pub(in crate::scene) fn resolved_local_opacity(&self, node: &KeptNode) -> f32 {
        if scene::SceneTraits::has(node, scene::SceneTraits::SPLITS_CHILDREN) {
            return local_opacity(node);
        }
        self.compositor
            .opacity(node.id)
            .unwrap_or_else(|| local_opacity(node))
    }

    /// Logical primitive opacity multiplied by compositor layer factors.
    pub fn compositor_paint_opacity(&self, node: StableNodeId, logical_opacity: f32) -> f32 {
        self.layered_paint_opacity(scene::VisualNode::Node(node), logical_opacity, true)
    }

    /// [`Self::compositor_paint_opacity`] for one primitive: one painted
    /// outside its node's layer ([`scene::ScenePrimitive::outside_own_layer`],
    /// a modal frame's scrim) leaves out that layer, which fades the card; triggered
    /// overlay surfaces and select menus use [`scene::VisualNode::Overlay`] so
    /// their trigger stays unaffected and their floating surface follows its
    /// [`nana_ui_core::OverlayMount`].
    pub fn compositor_primitive_opacity(&self, primitive: &scene::ScenePrimitive) -> f32 {
        let vn = scene::primitive_visual_node(&self.nodes, primitive);
        self.layered_paint_opacity(vn, primitive.opacity, !primitive.outside_own_layer)
    }

    fn layered_paint_opacity(&self, vn: scene::VisualNode, logical_opacity: f32, own: bool) -> f32 {
        if !self.compositor.has_presentation() {
            return logical_opacity.clamp(0.0, 1.0);
        }
        let tables = self.derived_projection();
        let factor = if own {
            tables.layer_factor(vn)
        } else {
            // Outside its node's own layer: under the layers above it.
            scene::visual_parent_of(&self.nodes, vn).map_or(1.0, |above| tables.layer_factor(above))
        };
        (logical_opacity * factor).clamp(0.0, 1.0)
    }

    /// The opacity track the painter evaluates for a primitive of `vn`, and
    /// the layer opacity it stands for. One painted outside its node's own
    /// layer (`own` false) takes the track its node inherits instead: the
    /// visual parent's, unless the node or that parent composites as a
    /// group, which holds every track above it.
    pub(super) fn gpu_opacity_for(
        &self,
        tables: &scene::derived::SceneProjectionTables,
        vn: scene::VisualNode,
        own: bool,
    ) -> (u32, Option<f32>) {
        if own {
            return tables.gpu_opacity(vn);
        }
        if matches!(vn, scene::VisualNode::Overlay(_))
            || scene::visual_is_opacity_group(&self.nodes, vn)
        {
            return (0, None);
        }
        match scene::visual_parent_of(&self.nodes, vn) {
            Some(above) if !scene::visual_is_opacity_group(&self.nodes, above) => {
                tables.gpu_opacity(above)
            }
            _ => (0, None),
        }
    }

    /// What this visual node's own layer does to the opacity below it: the
    /// presented opacity divided by the logical one it was derived from.
    pub(in crate::scene) fn visual_layer_opacity_factor(&self, vn: scene::VisualNode) -> f32 {
        if scene::visual_is_opacity_group(&self.nodes, vn) {
            return 1.0;
        }
        let id = vn.node_id();
        let Some(extracted) = self.nodes.get(&id) else {
            return 1.0;
        };
        let triggered_menu =
            scene::SceneTraits::has(extracted, scene::SceneTraits::SPLITS_CHILDREN);
        match vn {
            scene::VisualNode::Node(_) if triggered_menu => return 1.0,
            scene::VisualNode::Overlay(_) if !triggered_menu => return 1.0,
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
            scene::visual_ancestor_nodes(&self.nodes, scene::VisualNode::Node(node))
        {
            match vn {
                scene::VisualNode::Node(id) => {
                    if !scene::SceneTraits::has(extracted, scene::SceneTraits::SPLITS_CHILDREN)
                        && let Some(presented) = self.compositor.opacity(id)
                    {
                        opacity *= presented;
                    }
                }
                scene::VisualNode::Overlay(id) => {
                    if scene::SceneTraits::has(extracted, scene::SceneTraits::SPLITS_CHILDREN)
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
        for id in scene::ancestor_ids(&self.nodes, node) {
            if let Some(transform) = self.compositor.transform(id) {
                chain.push(transform);
            }
        }
        chain
            .into_iter()
            .rev()
            .fold(AffineTransform::IDENTITY, |acc, local| acc.then(local))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct LayerSnapshot {
    pub(super) eligible: bool,
    pub(super) eligible_since: Option<Duration>,
    pub(super) kind: CompositorLayerKind,
    pub(super) transform: AffineTransform,
    pub(super) opacity: f32,
    pub(super) has_opacity: bool,
    pub(super) clip: Option<ClipRectValue>,
    pub(super) effect: Option<ColorFilter>,
    pub(super) motion_streak: Option<[f32; 2]>,
    pub(super) bindings: Vec<CompositorMotionBinding>,
}

/// `placed` is where `node`'s box stands now ([`UiScene::placed_layout`]).
pub(super) fn layer_snapshot(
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
pub(super) fn shutter_streak(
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

pub(super) fn map_point(transform: AffineTransform, [x, y]: [f32; 2]) -> [f32; 2] {
    let [a, b, c, d, e, f] = transform.0;
    let [g, h] = transform.1;
    let w = g * x + h * y + 1.0;
    let w = if w.abs() < 1e-6 { 1.0 } else { w };
    [(a * x + c * y + e) / w, (b * x + d * y + f) / w]
}

/// `transform` about `node`'s pivot, on the page, its box at `placed`.
pub(super) fn affine_from_paint(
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
pub(super) fn presentation_pivot(node: &ExtractedNode) -> Option<[f32; 2]> {
    node.widget_paint
        .as_deref()
        .and_then(|w| w.presentation_pivot)
}

/// Whether `track` samples differently at some clock after `now`: not
/// finished there (or at the exact end of a non-forwards-filling timed track
/// whose overlay still applies at `now == end`), and not frozen by a pause.
pub(super) fn sample_changes_after(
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

pub(super) fn track_changes_after(track: &MotionTrack, now: Duration) -> bool {
    if track.playback.play_state == AnimationPlayState::Paused {
        return false;
    }
    let sample = evaluate_track(track, now);
    sample_changes_after(&sample, track.curve, track.playback)
}
