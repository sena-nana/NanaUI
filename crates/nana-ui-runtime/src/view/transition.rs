//! Enter, leave and move animations for the parts of a view whose shape
//! follows data (Vue `<Transition>` / `<TransitionGroup>`).
//!
//! ```ignore
//! when(open, panel).transition(Transition::fade(Duration::from_millis(150)));
//! each(items, |t| t.id, row).transition(Transition::slide(0.0, 8.0, ms(180)).moves(ms(200)));
//! ```
//!
//! A new row or branch plays its enter from the given opacity and transform
//! to its own. A removed one stays where it was, out of hit testing and
//! focus, plays its leave, and is despawned when the leave finishes; its
//! scope is disposed at once, so it no longer follows data, not even a
//! patch already queued by the change that removed it. With `moves`,
//! rows that change place slide from where they were (FLIP, on the
//! compositor), including when a leaving row is finally removed.
//!
//! Everything runs on the compositor track of the node: logical style is
//! never written. A transition with no enter or no leave skips that half.
//! An easing left unset is the installed theme's standard easing
//! ([`nana_ui_core::EasingRole::Standard`]), read when the animation starts.

use std::time::Duration;

use nana_ui_core::{PaintTransform, SizedTransform};

use super::style::Class;
use crate::Easing;

/// One half of a transition: where an entering node starts, or where a
/// leaving one ends, relative to its own opacity and transform.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presence {
    pub(crate) opacity: Option<f32>,
    pub(crate) transform: Option<SizedTransform>,
    pub(crate) duration: Duration,
    /// `None`: the theme's standard easing.
    pub(crate) easing: Option<Easing>,
    /// The transform's own curve, when it is not [`Self::easing`].
    pub(crate) transform_easing: Option<Easing>,
}

impl Presence {
    pub fn new(duration: Duration) -> Self {
        Self {
            opacity: None,
            transform: None,
            duration,
            easing: None,
            transform_easing: None,
        }
    }

    /// What two classes of a stylesheet say, as Vue's `<Transition>` reads
    /// them: `state` (`fade-enter-from`, `fade-leave-to`) has the opacity and
    /// the transform, and the `transition` of `active` (`fade-enter-active`)
    /// the duration and the easing. Read once, for the classes alone.
    pub fn of_classes(state: Class, active: Option<Class>) -> Self {
        let (layout, _) = state.alone();
        let mut presence = Self::new(Duration::ZERO);
        presence.opacity = layout.opacity;
        let (px, relative) = (
            layout.transforms.transform,
            layout.transforms.relative_translation,
        );
        if px.is_some() || relative.is_some() {
            presence.transform = Some(SizedTransform {
                px: px.unwrap_or(PaintTransform::IDENTITY),
                relative: relative.unwrap_or_default(),
            });
        }
        for item in active.map_or(&[][..], |active| active.alone().1) {
            match item.property {
                crate::AnimatableProperty::Opacity => presence.easing = item.easing,
                crate::AnimatableProperty::Transform => presence.transform_easing = item.easing,
                _ => continue,
            }
            presence.duration = presence.duration.max(item.duration);
        }
        presence
    }

    /// Take another time than [`Self::new`] or the classes gave.
    pub fn lasting(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn opacity(mut self, opacity: f32) -> Self {
        self.opacity = Some(opacity);
        self
    }

    /// A [`PaintTransform`], or a [`SizedTransform`] to travel by a share of
    /// the node's own size.
    pub fn transform(mut self, transform: impl Into<SizedTransform>) -> Self {
        self.transform = Some(transform.into());
        self
    }

    /// Offset by `(dx, dy)` logical pixels.
    pub fn translate(self, dx: f32, dy: f32) -> Self {
        self.transform(PaintTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: dx,
            f: dy,
        })
    }

    /// Scaled by `scale` around the node's transform origin.
    pub fn scale(self, scale: f32) -> Self {
        self.transform(PaintTransform {
            a: scale,
            b: 0.0,
            c: 0.0,
            d: scale,
            e: 0.0,
            f: 0.0,
        })
    }

    pub fn ease(mut self, easing: Easing) -> Self {
        self.easing = Some(easing);
        self
    }

    /// A curve of the transform's own, such as a settle with a small
    /// overshoot that the opacity must not share (it would pass 1). The
    /// opacity keeps [`Self::ease`]; both keep one duration and end together.
    pub fn ease_transform(mut self, easing: Easing) -> Self {
        self.transform_easing = Some(easing);
        self
    }

    /// Whether there is something to see and time to see it.
    pub fn plays(&self) -> bool {
        !self.duration.is_zero() && (self.opacity.is_some() || self.transform.is_some())
    }
}

/// One property that animates when a binding changes it (CSS
/// `transition: opacity 200ms ease`). See [`super::El::animate`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Implicit {
    pub property: crate::AnimatableProperty,
    pub duration: Duration,
    /// Delay before the transition begins.
    pub delay: Duration,
    /// `None`: the theme's standard easing.
    pub easing: Option<Easing>,
}

impl Implicit {
    pub const fn new(property: crate::AnimatableProperty, duration: Duration) -> Self {
        Self {
            property,
            duration,
            delay: Duration::ZERO,
            easing: None,
        }
    }

    pub const fn ease(mut self, easing: Easing) -> Self {
        self.easing = Some(easing);
        self
    }

    pub const fn delay(mut self, delay: Duration) -> Self {
        self.delay = delay;
        self
    }
}

/// Static keyframe value compiled from CSS `@keyframes`, resolved against the
/// live `StyleModelRef` at playback start when carrying a dynamic theme color.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub enum CompiledMotionValue {
    Scalar(f32),
    Color(fn() -> nana_ui_core::PaintColor),
    Transform(nana_ui_core::PaintTransform),
    /// A `transform` with lengths of the node's box or the viewport.
    SizedTransform(fn() -> nana_ui_core::SizedTransform),
    /// A whole `filter` value; a theme-tracked drop-shadow colour resolves at
    /// playback start like [`Self::Color`].
    Filter(fn() -> nana_ui_core::ColorFilter),
}

impl CompiledMotionValue {
    /// Whether the value follows the theme, so a palette change restarts it.
    pub fn is_theme_dynamic(&self) -> bool {
        match self {
            Self::Color(color) => color().is_theme_dynamic(),
            Self::Filter(filter) => filter()
                .drop_shadow
                .is_some_and(|shadow| shadow.color.is_theme_dynamic()),
            Self::Scalar(_) | Self::Transform(_) | Self::SizedTransform(_) => false,
        }
    }
}

impl std::fmt::Debug for CompiledMotionValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Scalar(v) => f.debug_tuple("Scalar").field(v).finish(),
            Self::Color(_) => f.write_str("Color(<fn>)"),
            Self::Transform(t) => f.debug_tuple("Transform").field(t).finish(),
            Self::SizedTransform(t) => f.debug_tuple("SizedTransform").field(&t()).finish(),
            Self::Filter(filter) => f.debug_tuple("Filter").field(&filter()).finish(),
        }
    }
}

impl PartialEq for CompiledMotionValue {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Scalar(a), Self::Scalar(b)) => a == b,
            (Self::Color(a), Self::Color(b)) => a() == b(),
            (Self::Transform(a), Self::Transform(b)) => a == b,
            (Self::SizedTransform(a), Self::SizedTransform(b)) => a() == b(),
            (Self::Filter(a), Self::Filter(b)) => a() == b(),
            _ => false,
        }
    }
}

/// One stop of a compiled `@keyframes` animation track.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompiledKeyframe {
    pub offset: f32,
    pub value: CompiledMotionValue,
    pub easing: Option<Easing>,
}

/// A compiled `@keyframes` animation attached to a stylesheet rule.
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KeyframeAnimation {
    pub name: &'static str,
    pub property: crate::AnimatableProperty,
    pub keyframes: &'static [CompiledKeyframe],
    pub duration_ms: f32,
    pub delay_ms: f32,
    pub curve: nana_ui_core::MotionCurve,
    pub iterations: nana_ui_core::AnimationIteration,
    pub direction: nana_ui_core::AnimationDirection,
    pub fill_mode: nana_ui_core::AnimationFillMode,
    pub play_state: nana_ui_core::AnimationPlayState,
}

/// How rows and branches enter, leave and move. See the module docs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Transition {
    pub(crate) enter: Option<Presence>,
    pub(crate) leave: Option<Presence>,
    /// `None` easing: the theme's standard easing.
    pub(crate) moves: Option<(Duration, Option<Easing>)>,
    /// Default shared-element morph policy for matching `El::shared_element`
    /// heroes inside this `<Transition>` / `<TransitionGroup>`.
    pub(crate) shared: Option<nana_ui_core::SharedElementTransition>,
}

impl Transition {
    /// Nothing animates until a half is set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Fade in from transparent and out to transparent.
    pub fn fade(duration: Duration) -> Self {
        let half = Presence::new(duration).opacity(0.0);
        Self {
            enter: Some(half),
            leave: Some(half),
            moves: None,
            shared: None,
        }
    }

    /// Fade and slide in from `(dx, dy)` away, and back out the same way.
    pub fn slide(dx: f32, dy: f32, duration: Duration) -> Self {
        let half = Presence::new(duration).opacity(0.0).translate(dx, dy);
        Self {
            enter: Some(half),
            leave: Some(half),
            moves: None,
            shared: None,
        }
    }

    /// Fade and grow from `scale`, and shrink back out.
    pub fn scale(scale: f32, duration: Duration) -> Self {
        let half = Presence::new(duration).opacity(0.0).scale(scale);
        Self {
            enter: Some(half),
            leave: Some(half),
            moves: None,
            shared: None,
        }
    }

    /// Shared-element hero transition policy for matching `El::shared_element`
    /// descendants across branches or `<TransitionGroup>` items.
    pub fn hero(policy: nana_ui_core::SharedElementTransition) -> Self {
        Self::new().shared(policy)
    }

    pub fn enter(mut self, enter: Presence) -> Self {
        self.enter = Some(enter);
        self
    }

    pub fn leave(mut self, leave: Presence) -> Self {
        self.leave = Some(leave);
        self
    }

    /// No enter animation: new rows appear at once.
    pub fn without_enter(mut self) -> Self {
        self.enter = None;
        self
    }

    /// No leave animation: removed rows go at once.
    pub fn without_leave(mut self) -> Self {
        self.leave = None;
        self
    }

    /// Rows that change place slide there over `duration` (Vue
    /// `<TransitionGroup>` move).
    pub fn moves(mut self, duration: Duration) -> Self {
        self.moves = Some((duration, None));
        self
    }

    /// Default policy for cross-node `El::shared_element` hero morphs inside
    /// this transition.
    pub fn shared(mut self, policy: nana_ui_core::SharedElementTransition) -> Self {
        self.shared = Some(policy);
        self
    }

    /// The easing of every half set so far and of moves.
    pub fn ease(mut self, easing: Easing) -> Self {
        for half in [&mut self.enter, &mut self.leave].into_iter().flatten() {
            half.easing = Some(easing);
        }
        if let Some((_, move_easing)) = &mut self.moves {
            *move_easing = Some(easing);
        }
        if let Some(shared) = &mut self.shared {
            *shared = shared.ease(easing);
        }
        self
    }
}
