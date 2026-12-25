//! GPU MotionDescriptor POD. Layout is the shader contract.
//!
//! Packed at start / retarget / cancel. Steady frames keep this blob and only
//! change the shared time uniform. Not a second evaluator: [`pack_descriptor`]
//! stores the same fields [`super::evaluate_descriptor`] reads.

use std::time::Duration;

use super::{
    descriptor::{MOTION_DESCRIPTOR_VERSION, MotionDescriptor},
    easing::Easing,
    ir::{ClipRectValue, FilterValue, Keyframe, MotionCurve, MotionValue, StepJump},
    playback::{AnimationDirection, AnimationFillMode, AnimationIteration, AnimationPlayState},
    property::AnimatableProperty,
};
use crate::PaintTransform;

pub const MOTION_GPU_VALUE_SIZE: usize = 80;
pub const MOTION_GPU_DESCRIPTOR_SIZE: usize = 384;
pub const MOTION_GPU_KEYFRAME_SIZE: usize = 112;
pub const MOTION_GPU_TIME_SIZE: usize = 16;

pub const MOTION_GPU_KIND_SCALAR: u32 = 0;
pub const MOTION_GPU_KIND_COLOR: u32 = 1;
pub const MOTION_GPU_KIND_TRANSFORM: u32 = 2;
pub const MOTION_GPU_KIND_DISCRETE: u32 = 3;
pub const MOTION_GPU_KIND_FILTER: u32 = 4;
pub const MOTION_GPU_KIND_CLIP: u32 = 5;

pub const MOTION_GPU_CURVE_EASING: u32 = 0;
pub const MOTION_GPU_CURVE_STEPS: u32 = 1;
pub const MOTION_GPU_CURVE_SPRING: u32 = 2;
pub const MOTION_GPU_CURVE_DECAY: u32 = 3;

pub const MOTION_GPU_EASING_LINEAR: u32 = 0;
pub const MOTION_GPU_EASING_OUT_CUBIC: u32 = 1;
pub const MOTION_GPU_EASING_IN_OUT_CUBIC: u32 = 2;
pub const MOTION_GPU_EASING_BEZIER: u32 = 3;

pub const MOTION_GPU_FLAG_LIVE: u32 = 1;

/// One interpolable value. `channels`/`extra`/`extra2`/`extra3` follow [`MotionValue`].
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionGpuValue {
    pub kind: u32,
    pub discrete: u32,
    pub _pad: [u32; 2],
    pub channels: [f32; 4],
    pub extra: [f32; 4],
    pub extra2: [f32; 4],
    pub extra3: [f32; 4],
}

impl MotionGpuValue {
    pub const fn vacant() -> Self {
        Self {
            kind: MOTION_GPU_KIND_SCALAR,
            discrete: 0,
            _pad: [0; 2],
            channels: [0.0; 4],
            extra: [0.0; 4],
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        }
    }
}

/// Shared presentation clock. Product frames write this without touching
/// the descriptor storage buffer.
///
/// Seconds and a fraction in `[0, 1)`. The shader subtracts integers before
/// converting the elapsed interval to `f32`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionGpuTime {
    pub now_secs: u32,
    pub now_subsec: f32,
    pub eval_motion_id: u32,
    pub _pad: u32,
}

impl MotionGpuTime {
    pub fn new(now: Duration) -> Self {
        let (now_secs, now_subsec) = pack_instant(now);
        Self {
            now_secs,
            now_subsec,
            eval_motion_id: 0,
            _pad: 0,
        }
    }

    pub fn with_eval(now: Duration, motion_id: u32) -> Self {
        Self {
            eval_motion_id: motion_id,
            ..Self::new(now)
        }
    }
}

/// Storage-buffer keyframe. `easing_kind == u32::MAX` inherits the track curve.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionGpuKeyframe {
    pub offset: f32,
    pub easing_kind: u32,
    pub _pad: [u32; 2],
    pub bezier: [f32; 4],
    pub value: MotionGpuValue,
}

impl MotionGpuKeyframe {
    pub fn dummy() -> Self {
        Self {
            offset: 0.0,
            easing_kind: u32::MAX,
            _pad: [0; 2],
            bezier: [0.0; 4],
            value: MotionGpuValue::vacant(),
        }
    }
}

/// One slab slot. Index equals [`super::MotionHandle::index`].
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MotionGpuDescriptor {
    pub generation: u32,
    pub codec: u32,
    pub property: u32,
    pub flags: u32,
    pub track_lo: u32,
    pub track_hi: u32,
    pub target_lo: u32,
    pub target_hi: u32,
    pub start_secs: u32,
    pub start_subsec: f32,
    pub delay: f32,
    pub duration: f32,
    pub paused_secs: u32,
    pub paused_subsec: f32,
    /// `1` when a pause timestamp is packed. `0` keeps the shared clock.
    pub paused_present: u32,
    pub _time_pad: u32,
    pub iteration: u32,
    pub direction: u32,
    pub fill: u32,
    pub play_state: u32,
    pub curve_kind: u32,
    pub easing_kind: u32,
    pub steps_count: u32,
    pub steps_jump: u32,
    pub bezier: [f32; 4],
    pub spring: [f32; 4],
    pub from: MotionGpuValue,
    pub to: MotionGpuValue,
    pub velocity: MotionGpuValue,
    pub keyframe_start: u32,
    pub keyframe_count: u32,
    pub version: u32,
    pub _end_pad: u32,
}

const _: () = assert!(std::mem::size_of::<MotionGpuValue>() == MOTION_GPU_VALUE_SIZE);
const _: () = assert!(std::mem::size_of::<MotionGpuDescriptor>() == MOTION_GPU_DESCRIPTOR_SIZE);
const _: () = assert!(std::mem::size_of::<MotionGpuKeyframe>() == MOTION_GPU_KEYFRAME_SIZE);
const _: () = assert!(std::mem::size_of::<MotionGpuTime>() == MOTION_GPU_TIME_SIZE);
const _: () = assert!(std::mem::align_of::<MotionGpuDescriptor>() <= 16);
const _: () = assert!(std::mem::offset_of!(MotionGpuDescriptor, start_secs) == 32);
const _: () = assert!(std::mem::offset_of!(MotionGpuDescriptor, bezier) == 96);

impl MotionGpuDescriptor {
    pub fn vacant(generation: u32) -> Self {
        Self {
            generation,
            codec: 0,
            property: 0,
            flags: 0,
            track_lo: 0,
            track_hi: 0,
            target_lo: 0,
            target_hi: 0,
            start_secs: 0,
            start_subsec: 0.0,
            delay: 0.0,
            duration: 0.0,
            paused_secs: 0,
            paused_subsec: 0.0,
            paused_present: 0,
            _time_pad: 0,
            iteration: 1,
            direction: 0,
            fill: 0,
            play_state: 0,
            curve_kind: 0,
            easing_kind: 0,
            steps_count: 0,
            steps_jump: 0,
            bezier: [0.0; 4],
            spring: [0.0; 4],
            from: MotionGpuValue::vacant(),
            to: MotionGpuValue::vacant(),
            velocity: MotionGpuValue::vacant(),
            keyframe_start: 0,
            keyframe_count: 0,
            version: u32::from(MOTION_DESCRIPTOR_VERSION),
            _end_pad: 0,
        }
    }

    pub fn is_live(self) -> bool {
        self.flags & MOTION_GPU_FLAG_LIVE != 0
    }
}

pub fn pack_value(value: MotionValue) -> MotionGpuValue {
    match value {
        MotionValue::Scalar(v) => MotionGpuValue {
            kind: MOTION_GPU_KIND_SCALAR,
            discrete: 0,
            _pad: [0; 2],
            channels: [v, 0.0, 0.0, 0.0],
            extra: [0.0; 4],
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        },
        MotionValue::Color(c) => MotionGpuValue {
            kind: MOTION_GPU_KIND_COLOR,
            discrete: 0,
            _pad: [0; 2],
            channels: c,
            extra: [0.0; 4],
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        },
        MotionValue::Transform(p) => MotionGpuValue {
            kind: MOTION_GPU_KIND_TRANSFORM,
            discrete: 0,
            _pad: [0; 2],
            channels: [p.a, p.b, p.c, p.d],
            extra: [p.e, p.f, 0.0, 0.0],
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        },
        // Tracks are bound in pixels; this is what one shows before its box
        // has a size.
        MotionValue::SizedTransform(v) => pack_value(MotionValue::Transform(v.px)),
        MotionValue::Filter(f) => MotionGpuValue {
            kind: MOTION_GPU_KIND_FILTER,
            discrete: 0,
            _pad: [0; 2],
            channels: [f.0[0], f.0[1], f.0[2], f.0[3]],
            extra: [f.0[4], f.0[5], f.0[6], f.0[7]],
            extra2: [f.0[8], f.0[9], f.0[10], f.0[11]],
            extra3: [f.0[12], f.0[13], 0.0, 0.0],
        },
        MotionValue::Discrete(tag) => MotionGpuValue {
            kind: MOTION_GPU_KIND_DISCRETE,
            discrete: tag,
            _pad: [0; 2],
            channels: [0.0; 4],
            extra: [0.0; 4],
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        },
        MotionValue::Clip(c) => MotionGpuValue {
            kind: MOTION_GPU_KIND_CLIP,
            discrete: 0,
            _pad: [0; 2],
            channels: [c.x, c.y, c.width, c.height],
            extra: c.radii,
            extra2: [0.0; 4],
            extra3: [0.0; 4],
        },
    }
}

pub fn unpack_value(value: MotionGpuValue) -> MotionValue {
    match value.kind {
        MOTION_GPU_KIND_COLOR => MotionValue::Color(value.channels),
        MOTION_GPU_KIND_TRANSFORM => MotionValue::Transform(PaintTransform {
            a: value.channels[0],
            b: value.channels[1],
            c: value.channels[2],
            d: value.channels[3],
            e: value.extra[0],
            f: value.extra[1],
        }),
        MOTION_GPU_KIND_FILTER => MotionValue::Filter(FilterValue([
            value.channels[0],
            value.channels[1],
            value.channels[2],
            value.channels[3],
            value.extra[0],
            value.extra[1],
            value.extra[2],
            value.extra[3],
            value.extra2[0],
            value.extra2[1],
            value.extra2[2],
            value.extra2[3],
            value.extra3[0],
            value.extra3[1],
        ])),
        MOTION_GPU_KIND_DISCRETE => MotionValue::Discrete(value.discrete),
        MOTION_GPU_KIND_CLIP => MotionValue::Clip(ClipRectValue {
            x: value.channels[0],
            y: value.channels[1],
            width: value.channels[2],
            height: value.channels[3],
            radii: value.extra,
        }),
        _ => MotionValue::Scalar(value.channels[0]),
    }
}

pub fn pack_property(property: AnimatableProperty) -> u32 {
    match property {
        AnimatableProperty::Transform => 0,
        AnimatableProperty::Opacity => 1,
        AnimatableProperty::Clip => 2,
        AnimatableProperty::Color => 3,
        AnimatableProperty::Background => 4,
        AnimatableProperty::Blur => 5,
        AnimatableProperty::Filter => 6,
        AnimatableProperty::Shadow => 7,
        AnimatableProperty::ShaderParameter => 8,
        AnimatableProperty::Width => 9,
        AnimatableProperty::Height => 10,
        AnimatableProperty::Padding => 11,
        AnimatableProperty::Margin => 12,
        AnimatableProperty::FontSize => 13,
        AnimatableProperty::FontAxis(_) => 14,
        AnimatableProperty::Display => 15,
        AnimatableProperty::Progress => 16,
    }
}

pub fn pack_keyframe(stop: &Keyframe) -> MotionGpuKeyframe {
    let (easing_kind, bezier) = match stop.easing {
        None => (u32::MAX, [0.0; 4]),
        Some(easing) => pack_easing(easing),
    };
    MotionGpuKeyframe {
        offset: stop.offset,
        easing_kind,
        _pad: [0; 2],
        bezier,
        value: pack_value(stop.value),
    }
}

pub fn pack_descriptor(
    descriptor: &MotionDescriptor,
    generation: u32,
    gpu_keyframe_start: u32,
) -> MotionGpuDescriptor {
    let (curve_kind, easing_kind, steps_count, steps_jump, bezier, spring) =
        pack_curve(descriptor.curve);
    let track = descriptor.track_id.get();
    let target = descriptor.slot.target.get();
    let (paused_secs, paused_subsec, paused_present) = match descriptor.playback.paused_at {
        Some(at) => {
            let (secs, subsec) = pack_instant(at);
            (secs, subsec, 1)
        }
        None => (0, 0.0, 0),
    };
    let (start_secs, start_subsec) = pack_instant(descriptor.timing.start);
    let iteration = match descriptor.playback.iteration_count {
        AnimationIteration::Infinite => 0,
        AnimationIteration::Count(count) => count,
    };
    MotionGpuDescriptor {
        generation,
        codec: u32::from(descriptor.codec.get()),
        property: pack_property(descriptor.property),
        flags: MOTION_GPU_FLAG_LIVE,
        track_lo: track as u32,
        track_hi: (track >> 32) as u32,
        target_lo: target as u32,
        target_hi: (target >> 32) as u32,
        start_secs,
        start_subsec,
        delay: duration_secs(descriptor.timing.delay),
        duration: duration_secs(descriptor.timing.duration),
        paused_secs,
        paused_subsec,
        paused_present,
        _time_pad: 0,
        iteration,
        direction: pack_direction(descriptor.playback.direction),
        fill: pack_fill(descriptor.playback.fill_mode),
        play_state: match descriptor.playback.play_state {
            AnimationPlayState::Running => 0,
            AnimationPlayState::Paused => 1,
        },
        curve_kind,
        easing_kind,
        steps_count,
        steps_jump,
        bezier,
        spring,
        from: pack_value(descriptor.from),
        to: pack_value(descriptor.to),
        velocity: pack_value(descriptor.velocity),
        keyframe_start: gpu_keyframe_start,
        keyframe_count: descriptor.keyframe_count,
        version: u32::from(descriptor.version),
        _end_pad: 0,
    }
}

pub fn duration_secs(duration: Duration) -> f32 {
    duration.as_secs_f32()
}

/// Whole seconds plus a fraction in `[0, 1)`. Clamp so a nanosecond count that
/// `f32` rounds up does not carry a second the [`Duration`] does not have.
fn pack_instant(duration: Duration) -> (u32, f32) {
    let secs = u32::try_from(duration.as_secs()).unwrap_or(u32::MAX);
    let subsec =
        (duration.subsec_nanos() as f32 / 1_000_000_000.0).min(f32::from_bits(0x3f7f_ffff));
    (secs, subsec)
}

pub fn as_bytes<T>(slice: &[T]) -> &[u8] {
    let len = std::mem::size_of_val(slice);
    if len == 0 {
        return &[];
    }
    unsafe { std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), len) }
}

fn pack_curve(curve: MotionCurve) -> (u32, u32, u32, u32, [f32; 4], [f32; 4]) {
    match curve {
        MotionCurve::Easing(easing) => {
            let (kind, bezier) = pack_easing(easing);
            (MOTION_GPU_CURVE_EASING, kind, 0, 0, bezier, [0.0; 4])
        }
        MotionCurve::Steps { count, jump } => (
            MOTION_GPU_CURVE_STEPS,
            MOTION_GPU_EASING_LINEAR,
            count,
            pack_jump(jump),
            [0.0; 4],
            [0.0; 4],
        ),
        MotionCurve::Spring(params) => (
            MOTION_GPU_CURVE_SPRING,
            MOTION_GPU_EASING_LINEAR,
            0,
            0,
            [0.0; 4],
            [params.stiffness, params.damping, params.mass, 0.0],
        ),
        MotionCurve::Decay(params) => (
            MOTION_GPU_CURVE_DECAY,
            MOTION_GPU_EASING_LINEAR,
            0,
            0,
            [0.0; 4],
            [0.0, 0.0, 0.0, params.time_constant],
        ),
    }
}

fn pack_easing(easing: Easing) -> (u32, [f32; 4]) {
    match easing {
        Easing::Linear => (MOTION_GPU_EASING_LINEAR, [0.0; 4]),
        Easing::EaseOutCubic => (MOTION_GPU_EASING_OUT_CUBIC, [0.0; 4]),
        Easing::EaseInOutCubic => (MOTION_GPU_EASING_IN_OUT_CUBIC, [0.0; 4]),
        Easing::CubicBezier(points) => (MOTION_GPU_EASING_BEZIER, points),
    }
}

fn pack_jump(jump: StepJump) -> u32 {
    match jump {
        StepJump::Start => 0,
        StepJump::End => 1,
        StepJump::None => 2,
        StepJump::Both => 3,
    }
}

fn pack_direction(direction: AnimationDirection) -> u32 {
    match direction {
        AnimationDirection::Normal => 0,
        AnimationDirection::Reverse => 1,
        AnimationDirection::Alternate => 2,
        AnimationDirection::AlternateReverse => 3,
    }
}

fn pack_fill(fill: AnimationFillMode) -> u32 {
    match fill {
        AnimationFillMode::None => 0,
        AnimationFillMode::Forwards => 1,
        AnimationFillMode::Backwards => 2,
        AnimationFillMode::Both => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::{
        AnimationPlayback, MotionCodecId, MotionCodecRegistry, MotionTargetId, MotionTiming,
        MotionTo, MotionTrack, MotionTrackId, compile_motion_descriptor,
    };

    #[test]
    fn packed_sizes_match_the_shader_contract() {
        assert_eq!(
            std::mem::size_of::<MotionGpuDescriptor>(),
            MOTION_GPU_DESCRIPTOR_SIZE
        );
        assert_eq!(
            std::mem::size_of::<MotionGpuKeyframe>(),
            MOTION_GPU_KEYFRAME_SIZE
        );
        assert_eq!(std::mem::size_of::<MotionGpuTime>(), MOTION_GPU_TIME_SIZE);
        assert_eq!(MOTION_GPU_DESCRIPTOR_SIZE % 16, 0);
        assert_eq!(MOTION_GPU_KEYFRAME_SIZE % 16, 0);
    }

    #[test]
    fn width_is_not_a_transform_gpu_codec() {
        assert_ne!(
            pack_property(AnimatableProperty::Width),
            pack_property(AnimatableProperty::Transform)
        );
        assert_eq!(u32::from(MotionCodecId::TRANSFORM.get()), 2);
        assert_eq!(MotionCodecId::for_property(AnimatableProperty::Width), None);
    }

    #[test]
    fn opacity_and_transform_round_trip_values() {
        let scalar = pack_value(MotionValue::Scalar(0.35));
        match unpack_value(scalar) {
            MotionValue::Scalar(v) => assert!((v - 0.35).abs() < 1e-6),
            other => panic!("{other:?}"),
        }
        let from = PaintTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 40.0,
            f: 8.0,
        };
        match unpack_value(pack_value(MotionValue::Transform(from))) {
            MotionValue::Transform(got) => {
                assert!((got.e - 40.0).abs() < 1e-6);
                assert!((got.f - 8.0).abs() < 1e-6);
            }
            other => panic!("{other:?}"),
        }
        let color = pack_value(MotionValue::Color([0.1, 0.2, 0.3, 1.0]));
        match unpack_value(color) {
            MotionValue::Color(c) => assert!((c[1] - 0.2).abs() < 1e-6),
            other => panic!("{other:?}"),
        }
        let filter = FilterValue([
            1.2, 0.9, 1.1, 45.0, 0.25, 0.85, 6.0, 3.0, 4.0, 8.0, 0.1, 0.2, 0.3, 0.75,
        ]);
        match unpack_value(pack_value(MotionValue::Filter(filter))) {
            MotionValue::Filter(got) => {
                for (a, b) in got.0.iter().zip(filter.0.iter()) {
                    assert!((a - b).abs() < 1e-6);
                }
            }
            other => panic!("{other:?}"),
        }
        let clip = ClipRectValue::new(-8.0, 2.0, 240.0, 88.0, [16.0, 12.0, 8.0, 4.0]);
        match unpack_value(pack_value(MotionValue::Clip(clip))) {
            MotionValue::Clip(got) => assert_eq!(got, clip),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn compile_then_pack_is_live_and_typed() {
        let registry = MotionCodecRegistry::builtin();
        let track = MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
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
        let compiled = compile_motion_descriptor(&track, &registry, None).expect("compile");
        let packed = pack_descriptor(&compiled.descriptor, 3, 0);
        assert!(packed.is_live());
        assert_eq!(packed.generation, 3);
        assert_eq!(packed.codec, u32::from(MotionCodecId::OPACITY.get()));
        assert_eq!(packed.property, pack_property(AnimatableProperty::Opacity));
        assert_eq!(packed.curve_kind, MOTION_GPU_CURVE_EASING);
        match compiled.descriptor.to {
            MotionValue::Scalar(v) => assert!((v - 1.0).abs() < 1e-6),
            other => panic!("{other:?}"),
        }
        assert!(matches!(track.to, MotionTo::Value(_)));
    }

    #[test]
    fn paused_instant_is_packed_separately_from_the_shared_clock() {
        let registry = MotionCodecRegistry::builtin();
        let paused_at = Duration::from_secs(86_400) + Duration::from_millis(25);
        let playback = crate::motion::AnimationPlayback {
            play_state: AnimationPlayState::Paused,
            paused_at: Some(paused_at),
            ..Default::default()
        };
        let track = MotionTrack::transition(
            MotionTrackId::new(1).unwrap(),
            MotionTargetId::new(1).unwrap(),
            AnimatableProperty::Opacity,
            MotionValue::Scalar(0.0),
            MotionValue::Scalar(1.0),
            MotionTiming::new(
                Duration::from_secs(86_400),
                Duration::from_millis(100),
                Duration::from_millis(16),
            ),
            MotionCurve::Easing(Easing::Linear),
            playback,
        );
        let compiled = compile_motion_descriptor(&track, &registry, None).expect("compile");
        let packed = pack_descriptor(&compiled.descriptor, 1, 0);
        let (secs, subsec) = pack_instant(paused_at);
        assert_eq!(packed.paused_present, 1);
        assert_eq!(packed.paused_secs, secs);
        assert_eq!(packed.paused_subsec, subsec);
        assert_eq!(packed.start_secs, 86_400);
    }
}
