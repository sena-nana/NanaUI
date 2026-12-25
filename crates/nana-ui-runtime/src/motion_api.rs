//! Rust L3 declarative motion frontend. Compiles to [`AnimationSpec`] /
//! [`MotionTrack`]; not a second timeline.

use std::{
    hash::{Hash, Hasher},
    time::Duration,
};

use nana_ui_core::{ClipRectValue, Spring};

use crate::{
    AnimatableProperty, AnimationDirection, AnimationFillMode, AnimationId, AnimationIteration,
    AnimationPlayState, AnimationPlayback, AnimationSpec, Easing, MotionCurve, MotionGraph,
    MotionInterrupt, MotionTiming, MotionTo, MotionTrack, MotionValue, MutationQueue, StableNodeId,
};

/// User-authored tracks share one hashed namespace so they never collide with
/// built-in component kind tags.
const USER_MOTION: u64 = 64;

/// One node's L3 motion handle. `transition` / `motion` compile to the same
/// [`AnimationSpec`] path CSS and built-ins already use.
pub struct NodeMotion<'a> {
    queue: &'a mut MutationQueue,
    id: StableNodeId,
    now: Duration,
}

impl<'a> NodeMotion<'a> {
    pub fn transition(self) -> TransitionBuilder<'a> {
        TransitionBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            opacity: None,
            transform: None,
            clip: None,
            color: None,
            background: None,
            width: None,
            height: None,
            font_axes: Vec::new(),
            duration: nana_ui_core::motion::HOVER_COLOR,
            easing: Easing::EaseOutCubic,
            delay: Duration::ZERO,
            started: false,
        }
    }

    pub fn motion(self, spring: Spring) -> SpringBuilder<'a> {
        let property = spring.implied_property();
        SpringBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            spring,
            property,
            started: false,
        }
    }

    pub fn timeline(self, graph: MotionGraph) -> TimelineBuilder<'a> {
        TimelineBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            graph,
            started: false,
        }
    }

    /// One side of a [fold](crate::fold): its opacity and transform run from
    /// `from` to `to` on one timing, each on its own curve, replacing what
    /// the node's own tracks were playing and holding both ends.
    pub fn fold(self, from: crate::fold::Pose, to: crate::fold::Pose) -> FoldBuilder<'a> {
        FoldBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            from,
            to,
            duration: nana_ui_core::motion::OVERLAY_FADE,
            fade: STANDARD_EASING,
            travel: STANDARD_EASING,
            started: false,
        }
    }

    /// Explicit FLIP: layout is already Last. Presentation translate plays to identity.
    pub fn flip(
        self,
        first: nana_ui_core::FlipRect,
        last: nana_ui_core::FlipRect,
    ) -> FlipBuilder<'a> {
        FlipBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            first,
            last,
            duration: nana_ui_core::motion::OVERLAY_FADE,
            easing: Easing::EaseOutCubic,
            animate_size: false,
            started: false,
        }
    }

    /// Cross-node shared-element hero morph claiming any pending `First`
    /// snapshot for `key` while keeping logical layout at `Last`.
    pub fn shared_element(
        self,
        key: impl Into<nana_ui_core::SharedElementKey>,
    ) -> SharedElementBuilder<'a> {
        SharedElementBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            key: key.into(),
            transition: nana_ui_core::SharedElementTransition::default(),
            started: false,
        }
    }

    /// Compositor rounded-rect bounds & clip morph on `AnimatableProperty::Clip`.
    /// Defaults to [`AnimationFillMode::Backwards`] so finished morphs auto-prune
    /// to zero idle tracks.
    pub fn clip_morph(self, from: ClipRectValue, to: ClipRectValue) -> ClipMorphBuilder<'a> {
        ClipMorphBuilder {
            queue: self.queue,
            target: self.id,
            now: self.now,
            from,
            to,
            duration: nana_ui_core::motion::OVERLAY_FADE,
            easing: STANDARD_EASING,
            delay: Duration::ZERO,
            fill_mode: AnimationFillMode::Backwards,
            started: false,
        }
    }
}

/// `node.transition().opacity(1.0).transform(t).duration(d).ease(e)`.
pub struct TransitionBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    opacity: Option<f32>,
    transform: Option<nana_ui_core::SizedTransform>,
    clip: Option<ClipRectValue>,
    color: Option<[f32; 4]>,
    background: Option<[f32; 4]>,
    width: Option<f32>,
    height: Option<f32>,
    font_axes: Vec<([u8; 4], f32)>,
    duration: Duration,
    easing: Easing,
    delay: Duration,
    started: bool,
}

impl TransitionBuilder<'_> {
    pub fn opacity(mut self, value: f32) -> Self {
        self.opacity = Some(value);
        self
    }

    /// A [`nana_ui_core::PaintTransform`], or a [`nana_ui_core::SizedTransform`] whose
    /// percentages follow the node's own size, also while the run plays.
    pub fn transform(mut self, value: impl Into<nana_ui_core::SizedTransform>) -> Self {
        self.transform = Some(value.into());
        self
    }

    pub fn clip(mut self, value: ClipRectValue) -> Self {
        self.clip = Some(value);
        self
    }

    pub fn color(mut self, rgba: [f32; 4]) -> Self {
        self.color = Some(rgba);
        self
    }

    pub fn background(mut self, rgba: [f32; 4]) -> Self {
        self.background = Some(rgba);
        self
    }

    pub fn width(mut self, value: f32) -> Self {
        self.width = Some(value);
        self
    }

    pub fn height(mut self, value: f32) -> Self {
        self.height = Some(value);
        self
    }

    /// One `font-variation-settings` axis, by tag, to `value` — the same
    /// per-axis track a CSS transition on `font-variation-settings` compiles
    /// to. It starts from the value the node's axes give `tag` now (declared
    /// or inherited). An axis the node's axes do not name has no value to
    /// start from (its default is the face's), so it takes `value` at once
    /// instead of inventing one; an axis the face lacks is ignored when the
    /// text is shaped, never mapped onto `wght`.
    pub fn font_axis(mut self, tag: [u8; 4], value: f32) -> Self {
        self.font_axes.retain(|(axis, _)| *axis != tag);
        self.font_axes.push((tag, value));
        self
    }

    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn ease(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let mut timing = MotionTiming::new(
            self.now,
            self.duration,
            crate::framework::COMPONENT_FRAME_INTERVAL,
        );
        timing.delay = self.delay;
        let curve = MotionCurve::Easing(self.easing);
        // Forwards: the run holds its target once it ends, over the logical
        // style, until the property is next written with another value.
        let playback = AnimationPlayback {
            iteration_count: AnimationIteration::ONCE,
            direction: AnimationDirection::Normal,
            fill_mode: AnimationFillMode::Forwards,
            play_state: AnimationPlayState::Running,
            paused_at: None,
        };
        if let Some(opacity) = self.opacity {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Opacity,
                MotionValue::Scalar(opacity),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(transform) = self.transform {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Transform,
                transform.into(),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(clip) = self.clip {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Clip,
                MotionValue::Clip(clip),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(color) = self.color {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Color,
                MotionValue::Color(color),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(background) = self.background {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Background,
                MotionValue::Color(background),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(width) = self.width {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Width,
                MotionValue::Scalar(width),
                timing,
                curve,
                playback,
            ));
        }
        if let Some(height) = self.height {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::Height,
                MotionValue::Scalar(height),
                timing,
                curve,
                playback,
            ));
        }
        for &(tag, value) in &self.font_axes {
            self.queue.start_animation(user_spec(
                self.target,
                AnimatableProperty::FontAxis(tag),
                MotionValue::Scalar(value),
                timing,
                curve,
                playback,
            ));
        }
    }
}

impl Drop for TransitionBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// `node.motion(Spring::to(1.0).stiffness(..).damping(..)).opacity()`.
pub struct SpringBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    spring: Spring,
    property: Option<AnimatableProperty>,
    started: bool,
}

impl SpringBuilder<'_> {
    pub fn opacity(mut self) -> Self {
        self.property = Some(AnimatableProperty::Opacity);
        self
    }

    pub fn transform(mut self) -> Self {
        self.property = Some(AnimatableProperty::Transform);
        self
    }

    /// Springs one font axis to the rest value, from its current value. See
    /// [`TransitionBuilder::font_axis`].
    pub fn font_axis(mut self, tag: [u8; 4]) -> Self {
        self.property = Some(AnimatableProperty::FontAxis(tag));
        self
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let Some(property) = self.property else {
            return;
        };
        let rest = self.spring.rest_value();
        self.queue.start_animation(user_spec(
            self.target,
            property,
            rest,
            MotionTiming::new(
                self.now,
                Duration::from_millis(1),
                crate::framework::COMPONENT_FRAME_INTERVAL,
            ),
            MotionCurve::Spring(self.spring.params()),
            AnimationPlayback {
                iteration_count: AnimationIteration::ONCE,
                direction: AnimationDirection::Normal,
                fill_mode: AnimationFillMode::Forwards,
                play_state: AnimationPlayState::Running,
                paused_at: None,
            },
        ));
    }
}

impl Drop for SpringBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// `Timeline::parallel` / `sequence` compiled through the same spec path.
pub struct TimelineBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    graph: MotionGraph,
    started: bool,
}

impl TimelineBuilder<'_> {
    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let graph = std::mem::replace(&mut self.graph, MotionGraph::parallel(Vec::new()));
        for mut track in graph.compile() {
            track.timing.start = track.timing.start.saturating_add(self.now);
            if let Some(target) = nana_ui_core::motion::MotionTargetId::new(self.target.get()) {
                track.target = target;
            }
            // Keyed on the track as well as the property: a sequence that
            // fades opacity in and then out compiles to two tracks on one
            // property, and one id for both would let the second overwrite the
            // first in the same mutation batch — only the last stage would
            // ever play. The caller's own `MotionTrackId`s are stable across
            // rebuilds of the same timeline, so re-running one still replaces
            // it rather than stacking a second copy.
            let Some(id) = user_timeline_animation_id(self.target, track.property, track.id) else {
                continue;
            };
            let Some(target) = StableNodeId::new(track.target.get()) else {
                continue;
            };
            self.queue.start_animation(
                AnimationSpec::from_track(id, target, &track)
                    .with_interrupt(MotionInterrupt::Retarget),
            );
        }
    }
}

impl Drop for TimelineBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// `node.flip(first, last).duration(d).ease(e)`. Layout stays Last.
pub struct FlipBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    first: nana_ui_core::FlipRect,
    last: nana_ui_core::FlipRect,
    duration: Duration,
    easing: Easing,
    animate_size: bool,
    started: bool,
}

impl FlipBuilder<'_> {
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn ease(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    /// Shared-element size: real Layout-class width/height, never a scale.
    pub fn animate_size(mut self) -> Self {
        self.animate_size = true;
        self
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        self.queue.start_layout_flip(
            self.target,
            self.first,
            self.last,
            self.now,
            self.duration,
            self.easing,
        );
        if self.animate_size && self.first.size_differs(self.last) {
            let mut timing = MotionTiming::new(
                self.now,
                self.duration,
                crate::framework::COMPONENT_FRAME_INTERVAL,
            );
            timing.delay = Duration::ZERO;
            let curve = MotionCurve::Easing(self.easing);
            let playback = AnimationPlayback {
                iteration_count: AnimationIteration::ONCE,
                direction: AnimationDirection::Normal,
                fill_mode: AnimationFillMode::Forwards,
                play_state: AnimationPlayState::Running,
                paused_at: None,
            };
            if (self.first.width - self.last.width).abs() > 1e-4 {
                let mut spec = user_spec(
                    self.target,
                    AnimatableProperty::Width,
                    MotionValue::Scalar(self.last.width),
                    timing,
                    curve,
                    playback,
                );
                spec.from = MotionValue::Scalar(self.first.width);
                spec.interrupt = MotionInterrupt::Replace;
                self.queue.start_animation(spec);
            }
            if (self.first.height - self.last.height).abs() > 1e-4 {
                let mut spec = user_spec(
                    self.target,
                    AnimatableProperty::Height,
                    MotionValue::Scalar(self.last.height),
                    timing,
                    curve,
                    playback,
                );
                spec.from = MotionValue::Scalar(self.first.height);
                spec.interrupt = MotionInterrupt::Replace;
                self.queue.start_animation(spec);
            }
        }
    }
}

impl Drop for FlipBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// `node.clip_morph(from, to).duration(d).ease(e)`. Layout stays Last.
pub struct ClipMorphBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    from: ClipRectValue,
    to: ClipRectValue,
    duration: Duration,
    easing: Easing,
    delay: Duration,
    fill_mode: AnimationFillMode,
    started: bool,
}

impl ClipMorphBuilder<'_> {
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn ease(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    pub fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }

    pub fn fill_mode(mut self, fill_mode: AnimationFillMode) -> Self {
        self.fill_mode = fill_mode;
        self
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let mut timing = MotionTiming::new(
            self.now,
            self.duration,
            crate::framework::COMPONENT_FRAME_INTERVAL,
        );
        timing.delay = self.delay;
        let playback = AnimationPlayback {
            iteration_count: AnimationIteration::ONCE,
            direction: AnimationDirection::Normal,
            fill_mode: self.fill_mode,
            play_state: AnimationPlayState::Running,
            paused_at: None,
        };
        self.queue.start_animation(AnimationSpec {
            id: AnimationId::for_node(self.target, AnimatableProperty::Clip),
            target: self.target,
            timing,
            playback,
            curve: MotionCurve::Easing(self.easing),
            property: AnimatableProperty::Clip,
            from: MotionValue::Clip(self.from),
            to: MotionTo::Value(MotionValue::Clip(self.to)),
            velocity: MotionValue::Clip(self.from).zero_velocity(),
            interrupt: MotionInterrupt::Replace,
            layer: crate::MotionLayer::Runtime,
        });
    }
}

impl Drop for ClipMorphBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// `node.shared_element(key).duration(d).ease(e).layout_size()`.
pub struct SharedElementBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    key: nana_ui_core::SharedElementKey,
    transition: nana_ui_core::SharedElementTransition,
    started: bool,
}

impl SharedElementBuilder<'_> {
    pub fn duration(mut self, duration: Duration) -> Self {
        self.transition = nana_ui_core::SharedElementTransition {
            duration,
            ..self.transition
        };
        self
    }

    pub fn ease(mut self, easing: Easing) -> Self {
        self.transition = self.transition.ease(easing);
        self
    }

    pub fn size_mode(mut self, mode: nana_ui_core::SharedElementSizeMode) -> Self {
        self.transition = self.transition.size_mode(mode);
        self
    }

    /// Animate `Width`/`Height` through the Layout-class overlay (`never` scale).
    pub fn layout_size(self) -> Self {
        self.size_mode(nana_ui_core::SharedElementSizeMode::LayoutSize)
    }

    /// Animate presentation clip progress on the compositor without reflow.
    pub fn clip_presentation(self) -> Self {
        self.size_mode(nana_ui_core::SharedElementSizeMode::ClipPresentation)
    }

    pub fn cross_fade(mut self, enabled: bool) -> Self {
        self.transition = self.transition.cross_fade(enabled);
        self
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        self.queue
            .claim_shared_element(self.target, self.key.clone(), self.transition, self.now);
    }
}

impl Drop for SharedElementBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

/// The default theme's settling curve, until a fold or clip morph names its
/// own.
const STANDARD_EASING: Easing =
    nana_ui_core::MotionTokens::DEFAULT.easing(nana_ui_core::EasingRole::Standard);

/// `node.fold(from, to).duration(d).fade(e).travel(e)`.
pub struct FoldBuilder<'a> {
    queue: &'a mut MutationQueue,
    target: StableNodeId,
    now: Duration,
    from: crate::fold::Pose,
    to: crate::fold::Pose,
    duration: Duration,
    fade: Easing,
    travel: Easing,
    started: bool,
}

impl FoldBuilder<'_> {
    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    /// The opacity's curve.
    pub fn fade(mut self, easing: Easing) -> Self {
        self.fade = easing;
        self
    }

    /// The transform's curve.
    pub fn travel(mut self, easing: Easing) -> Self {
        self.travel = easing;
        self
    }

    /// One curve for both.
    pub fn ease(self, easing: Easing) -> Self {
        self.fade(easing).travel(easing)
    }

    pub fn start(mut self) {
        self.commit();
    }

    fn commit(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        let run = |property, from, to, easing| {
            AnimationSpec::run(self.target, property, from, to, self.now, self.duration)
                .with_curve(MotionCurve::Easing(easing))
        };
        let opacity = run(
            AnimatableProperty::Opacity,
            MotionValue::Scalar(self.from.opacity),
            MotionValue::Scalar(self.to.opacity),
            self.fade,
        );
        let transform = run(
            AnimatableProperty::Transform,
            MotionValue::Transform(self.from.transform),
            MotionValue::Transform(self.to.transform),
            self.travel,
        );
        self.queue.start_animation(opacity);
        self.queue.start_animation(transform);
    }
}

impl Drop for FoldBuilder<'_> {
    fn drop(&mut self) {
        self.commit();
    }
}

impl MutationQueue {
    /// L3 node handle. `now` is the host monotonic clock already used by
    /// [`AnimationSpec`] timing.
    pub fn node(&mut self, id: StableNodeId, now: Duration) -> NodeMotion<'_> {
        NodeMotion {
            queue: self,
            id,
            now,
        }
    }
}

impl AnimationSpec {
    pub fn from_track(id: AnimationId, target: StableNodeId, track: &MotionTrack) -> Self {
        Self {
            id,
            target,
            timing: track.timing,
            playback: track.playback,
            curve: track.curve,
            property: track.property,
            from: track.from,
            to: track.to.clone(),
            velocity: track.velocity,
            interrupt: MotionInterrupt::Replace,
            layer: crate::MotionLayer::Runtime,
        }
    }
}

impl AnimationId {
    /// `target`'s own track for `property`: the one
    /// [`NodeMotion::transition`] and the view layer's transitions run on.
    /// A run started with it replaces theirs, and its events carry it.
    pub fn for_node(target: StableNodeId, property: AnimatableProperty) -> Self {
        user_animation_id(target, property)
            .unwrap_or_else(|| AnimationId::new(target.get()).expect("node ids are nonzero"))
    }
}

impl AnimationSpec {
    /// One run of `target`'s `property` from `from` to `to`, `duration` long
    /// from `now`, on the node's own track ([`AnimationId::for_node`]). It
    /// replaces whatever that track was playing and starts at `from`, not at
    /// the presented value; it shows `from` through a delay and holds `to`
    /// once it ends (`fill: both`); linear until
    /// [`with_curve`](Self::with_curve). The other `with_*` builders adjust
    /// the rest, as on [`AnimationSpec::new`].
    pub fn run(
        target: StableNodeId,
        property: AnimatableProperty,
        from: MotionValue,
        to: impl Into<MotionTo>,
        now: Duration,
        duration: Duration,
    ) -> Self {
        Self {
            id: AnimationId::for_node(target, property),
            target,
            timing: MotionTiming::new(now, duration, crate::framework::COMPONENT_FRAME_INTERVAL),
            playback: AnimationPlayback {
                iteration_count: AnimationIteration::ONCE,
                direction: AnimationDirection::Normal,
                fill_mode: AnimationFillMode::Both,
                play_state: AnimationPlayState::Running,
                paused_at: None,
            },
            curve: MotionCurve::Easing(Easing::Linear),
            property,
            velocity: from.zero_velocity(),
            from,
            to: to.into(),
            interrupt: MotionInterrupt::Replace,
            layer: crate::MotionLayer::Runtime,
        }
    }
}

pub fn user_animation_id(
    target: StableNodeId,
    property: AnimatableProperty,
) -> Option<AnimationId> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write_u64(USER_MOTION);
    hasher.write_u64(target.get());
    // A font axis's tag is part of it: `wdth` and `BEVL` are two tracks.
    property.hash(&mut hasher);
    AnimationId::new(hasher.finish())
}

/// One id per (node, property, track) for a compiled timeline.
fn user_timeline_animation_id(
    target: StableNodeId,
    property: AnimatableProperty,
    track: nana_ui_core::motion::MotionTrackId,
) -> Option<AnimationId> {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    hasher.write_u64(USER_MOTION);
    hasher.write_u64(target.get());
    // A font axis's tag is part of it: `wdth` and `BEVL` are two tracks.
    property.hash(&mut hasher);
    hasher.write_u64(track.get());
    AnimationId::new(hasher.finish())
}

/// A one-shot run from `from` to `to` on the node's user track for
/// `property`, replacing whatever that track was playing: an enter or leave
/// of the view layer's transitions.
#[allow(clippy::too_many_arguments)]
pub(crate) fn presence_spec(
    target: StableNodeId,
    property: AnimatableProperty,
    from: MotionValue,
    to: MotionValue,
    now: Duration,
    duration: Duration,
    easing: Easing,
    fill_mode: AnimationFillMode,
) -> AnimationSpec {
    let mut spec = AnimationSpec::run(target, property, from, to, now, duration)
        .with_curve(MotionCurve::Easing(easing));
    spec.playback.fill_mode = fill_mode;
    spec
}

fn user_spec(
    target: StableNodeId,
    property: AnimatableProperty,
    to: MotionValue,
    timing: MotionTiming,
    curve: MotionCurve,
    playback: AnimationPlayback,
) -> AnimationSpec {
    let id = user_animation_id(target, property)
        .unwrap_or_else(|| AnimationId::new(target.get()).expect("node ids are nonzero"));
    AnimationSpec {
        id,
        target,
        timing,
        playback,
        curve,
        property,
        from: to,
        to: MotionTo::Value(to),
        velocity: to.zero_velocity(),
        interrupt: MotionInterrupt::Retarget,
        layer: crate::MotionLayer::Runtime,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A run is a one-shot on the node's own track: it starts where it is
    /// told, replaces what the track played, holds both ends, and shares its
    /// id with a transition of the same node and property.
    #[test]
    fn a_run_is_a_held_one_shot_on_the_nodes_own_track() {
        let node = StableNodeId::new(7).unwrap();
        let spec = AnimationSpec::run(
            node,
            AnimatableProperty::Opacity,
            MotionValue::Scalar(0.25),
            MotionValue::Scalar(1.0),
            Duration::from_millis(100),
            Duration::from_millis(200),
        );
        assert_eq!(
            spec.id,
            AnimationId::for_node(node, AnimatableProperty::Opacity)
        );
        assert_ne!(
            spec.id,
            AnimationId::for_node(node, AnimatableProperty::Transform)
        );
        assert_eq!(spec.from, MotionValue::Scalar(0.25));
        assert_eq!(spec.to, MotionTo::Value(MotionValue::Scalar(1.0)));
        assert_eq!(spec.interrupt, MotionInterrupt::Replace);
        assert_eq!(spec.playback.fill_mode, AnimationFillMode::Both);
        assert_eq!(spec.playback.iteration_count, AnimationIteration::ONCE);

        let mut queue = MutationQueue::new();
        queue
            .node(node, Duration::ZERO)
            .transition()
            .opacity(0.0)
            .start();
        let ids: Vec<_> = queue
            .as_slice()
            .iter()
            .filter_map(|mutation| match mutation {
                crate::UiMutation::StartAnimation { animation } => Some(animation.id),
                _ => None,
            })
            .collect();
        assert_eq!(ids, [spec.id], "a transition runs on the same track");
    }

    #[test]
    fn clip_morph_runs_on_clip_track_with_zero_layout_mutation() {
        use crate::{DocumentId, LayoutBox, NodeKind, NodeStyle, UiWorld};
        let mut world = UiWorld::new();
        let doc = DocumentId::new(1).unwrap();
        let node = StableNodeId::new(9).unwrap();
        let mut style = NodeStyle::default();
        style.layout_mut().border_radius = Some(18.0);
        let mut init = MutationQueue::new();
        init.create(node, doc, NodeKind::Element { tag: "div".into() });
        init.set_style(node, style);
        init.write_layout(
            node,
            LayoutBox {
                x: 20.0,
                y: 30.0,
                width: 300.0,
                height: 120.0,
            },
        );
        world.commit(init).unwrap();

        let from = ClipRectValue::uniform(0.0, 0.0, 120.0, 32.0, 16.0);
        let to = ClipRectValue::uniform(0.0, 0.0, 300.0, 120.0, 18.0);
        let mut q = MutationQueue::new();
        q.node(node, Duration::ZERO)
            .clip_morph(from, to)
            .duration(Duration::from_millis(200))
            .ease(Easing::Linear)
            .start();
        world.commit(q).unwrap();

        world.advance_animations(Duration::from_millis(100));
        match world.presentation_applied_value(
            node,
            AnimatableProperty::Clip,
            Duration::from_millis(100),
        ) {
            Some(MotionValue::Clip(c)) => {
                assert!((c.width - 210.0).abs() < 1e-3);
                assert!((c.height - 76.0).abs() < 1e-3);
                assert!((c.radii[0] - 17.0).abs() < 1e-3);
            }
            other => panic!("expected Clip presentation value, got {other:?}"),
        }
        let counters = world.motion_work_counters();
        assert_eq!(counters.layout_nodes_from_animation, 0);
        assert_eq!(counters.uiworld_mutations_from_animation, 0);

        // Retarget mid-flight via transition().clip(...) on the same track.
        let retarget_to = ClipRectValue::uniform(0.0, 0.0, 180.0, 48.0, 24.0);
        let mut q2 = MutationQueue::new();
        q2.node(node, Duration::from_millis(100))
            .transition()
            .clip(retarget_to)
            .duration(Duration::from_millis(100))
            .ease(Easing::Linear)
            .start();
        world.commit(q2).unwrap();
        world.advance_animations(Duration::from_millis(150));
        match world.presentation_applied_value(
            node,
            AnimatableProperty::Clip,
            Duration::from_millis(150),
        ) {
            Some(MotionValue::Clip(c)) => {
                assert!((c.width - 195.0).abs() < 1e-3);
                assert!((c.height - 62.0).abs() < 1e-3);
            }
            other => panic!("expected retargeted Clip, got {other:?}"),
        }

        // Start a Backwards clip_morph and confirm auto-prune after finish -> 0 active tracks.
        let mut q3 = MutationQueue::new();
        q3.node(node, Duration::from_millis(150))
            .clip_morph(from, to)
            .duration(Duration::from_millis(100))
            .start();
        world.commit(q3).unwrap();
        world.advance_animations(Duration::from_millis(300));
        assert!(
            world
                .presentation_applied_value(
                    node,
                    AnimatableProperty::Clip,
                    Duration::from_millis(300),
                )
                .is_none(),
            "Backwards fill clip_morph must prune once finished"
        );
    }
}
