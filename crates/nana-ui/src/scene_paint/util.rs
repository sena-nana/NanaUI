//! Shared housekeeping helpers for `scene_paint` pipelines.

use crate::gpu_work::ManagedBuffer;
pub(super) use crate::gpu_work::{BufferKind, Realloc};

/// Consecutive idle frames before oversized or unused GPU scratch buffers and
/// textures shrink back to their steady-state footprint.
pub(super) const SHRINK_IDLE_FRAMES: u32 = 120;

/// Tracks consecutive idle frames for deferred GPU resource shrinking.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct IdleDecay {
    frames: u32,
}

impl IdleDecay {
    pub(super) const fn elapsed(&self) -> u32 {
        self.frames
    }

    pub(super) fn reset(&mut self) {
        self.frames = 0;
    }

    /// Advance by one idle frame. Returns `true` and resets the counter once
    /// [`SHRINK_IDLE_FRAMES`] consecutive idle frames have elapsed.
    pub(super) fn tick(&mut self) -> bool {
        self.frames = self.frames.saturating_add(1);
        if self.frames >= SHRINK_IDLE_FRAMES {
            self.frames = 0;
            true
        } else {
            false
        }
    }

    /// One frame of a shrink window: [`Self::tick`] while `oversized` holds,
    /// [`Self::reset`] on the first frame it does not. Returns `true` on the
    /// frame the window elapses.
    pub(super) fn tick_while(&mut self, oversized: bool) -> bool {
        if oversized {
            self.tick()
        } else {
            self.reset();
            false
        }
    }
}

/// When a buffer counts as much larger than the frame needs. `fit` is
/// [`CapacityPolicy::fit`] of what the frame needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Slack {
    /// Never: the buffer only grows.
    Never,
    /// At `capacity >= times * fit`.
    AtLeast(usize),
    /// At `capacity > times * fit`.
    MoreThan(usize),
}

/// What a frame lets a buffer's capacity do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Resize {
    /// Replace only a buffer too small for the frame.
    GrowOnly,
    /// Also replace one its policy calls [oversized](CapacityPolicy::oversized).
    ShrinkOversized,
    /// Replace any buffer that is not exactly the frame's fit.
    SnapToFit,
}

impl Resize {
    /// [`Self::ShrinkOversized`] on the frame a shrink window elapsed,
    /// [`Self::GrowOnly`] on every other.
    pub(super) const fn shrink_oversized_if(elapsed: bool) -> Self {
        if elapsed {
            Self::ShrinkOversized
        } else {
            Self::GrowOnly
        }
    }
}

/// How the capacity of a power-of-two scratch buffer follows what a frame
/// needs, in whatever unit the buffer counts (rows, vertices, bytes).
///
/// The policy only decides. The caller owns the capacity it is asked about,
/// the [`IdleDecay`] that spaces shrinks out, and everything a replacement
/// invalidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CapacityPolicy {
    /// A frame needing less than this is fitted as if it needed this much.
    pub(super) floor: usize,
    pub(super) slack: Slack,
}

impl CapacityPolicy {
    /// The capacity a frame needing `needed` is given: the next power of two
    /// holding both it and the floor.
    pub(super) const fn fit(&self, needed: usize) -> usize {
        let wanted = if needed > self.floor {
            needed
        } else {
            self.floor
        };
        wanted.next_power_of_two()
    }

    /// Whether `capacity` is past this policy's [`Slack`] for a frame needing
    /// `needed`: what a shrink window counts frames of.
    pub(super) const fn oversized(&self, capacity: usize, needed: usize) -> bool {
        let fit = self.fit(needed);
        match self.slack {
            Slack::Never => false,
            Slack::AtLeast(times) => capacity >= fit.saturating_mul(times),
            Slack::MoreThan(times) => capacity > fit.saturating_mul(times),
        }
    }

    /// Whether `capacity` is more than a frame needing nothing is given
    /// room for: what an idle target's shrink window counts frames of.
    pub(super) const fn above_floor(&self, capacity: usize) -> bool {
        capacity > self.floor
    }

    /// The capacity to replace the buffer at, or `None` to keep it. A buffer
    /// too small for `needed` is replaced whatever `resize` says.
    pub(super) const fn plan(
        &self,
        capacity: usize,
        needed: usize,
        resize: Resize,
    ) -> Option<usize> {
        let fit = self.fit(needed);
        let replace = needed > capacity
            || match resize {
                Resize::GrowOnly => false,
                Resize::ShrinkOversized => self.oversized(capacity, needed),
                Resize::SnapToFit => capacity != fit,
            };
        if replace { Some(fit) } else { None }
    }
}

/// Fixed-size uniform buffer paired with a CPU shadow copy so unchanged frames
/// perform zero `queue.write_buffer` uploads.
pub(super) struct ShadowUniform<const N: usize> {
    buffer: ManagedBuffer,
    shadow: [u8; N],
    dirty: bool,
}

impl<const N: usize> ShadowUniform<N> {
    pub(super) fn new(device: &wgpu::Device, label: &'static str) -> Self {
        let buffer = ManagedBuffer::new(device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: N as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        }));
        Self {
            buffer,
            shadow: [0u8; N],
            dirty: true,
        }
    }

    pub(super) fn buffer(&self) -> &ManagedBuffer {
        &self.buffer
    }

    pub(super) fn as_entire_binding(&self) -> wgpu::BindingResource<'_> {
        self.buffer.as_entire_binding()
    }

    pub(super) fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Upload `bytes` only when the buffer has never been written, was marked
    /// dirty, or its bytes differ from the last uploaded shadow copy.
    pub(super) fn write_if_changed(
        &mut self,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        bytes: &[u8; N],
    ) -> bool {
        self.write_if_changed_with(bytes, |buffer, payload| {
            if let Some(work) = gpu_work {
                work.write_buffer(queue, buffer, 0, payload);
            } else {
                queue.write_buffer(buffer, 0, payload);
            }
        })
    }

    /// Custom-writer variant of [`Self::write_if_changed`] for ordered frame
    /// writers that stage uploads into an encoder instead of `queue`.
    pub(super) fn write_if_changed_with(
        &mut self,
        bytes: &[u8; N],
        write: impl FnOnce(&wgpu::Buffer, &[u8; N]),
    ) -> bool {
        if !self.dirty && &self.shadow == bytes {
            return false;
        }
        write(&self.buffer, bytes);
        self.shadow = *bytes;
        self.dirty = false;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_decay_triggers_on_shrink_threshold_and_resets() {
        let mut decay = IdleDecay::default();
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!decay.tick());
        }
        assert!(decay.tick());
        // Subsequent cycle starts fresh.
        assert!(!decay.tick());
        decay.reset();
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!decay.tick());
        }
        assert!(decay.tick());
    }

    #[test]
    fn tick_while_restarts_the_window_on_a_frame_that_is_not_oversized() {
        let mut decay = IdleDecay::default();
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!decay.tick_while(true));
        }
        assert!(!decay.tick_while(false));
        assert_eq!(decay.elapsed(), 0);
        for _ in 0..SHRINK_IDLE_FRAMES - 1 {
            assert!(!decay.tick_while(true));
        }
        assert!(decay.tick_while(true));
        // Elapsing starts the next window from nothing.
        assert_eq!(decay.elapsed(), 0);
    }

    const ROWS: CapacityPolicy = CapacityPolicy {
        floor: 16,
        slack: Slack::AtLeast(4),
    };

    #[test]
    fn fit_is_the_power_of_two_holding_the_need_and_the_floor() {
        assert_eq!(ROWS.fit(0), 16);
        assert_eq!(ROWS.fit(16), 16);
        assert_eq!(ROWS.fit(17), 32);
        assert_eq!(ROWS.fit(1000), 1024);
        // A floor that is no power of two is rounded like any other need.
        let arena = CapacityPolicy {
            floor: 768,
            slack: Slack::MoreThan(4),
        };
        assert_eq!(arena.fit(0), 1024);
        assert_eq!(arena.fit(1025), 2048);
    }

    /// Under a power-of-two floor, clamping to it before or after rounding is
    /// the same capacity; a floor like 768 is where the two part.
    #[test]
    fn fit_equals_round_then_clamp_for_a_power_of_two_floor() {
        for floor in [1usize, 64, 65_536] {
            let policy = CapacityPolicy {
                floor,
                slack: Slack::Never,
            };
            for needed in (0..=4 * floor).step_by((floor / 16).max(1)) {
                assert_eq!(
                    policy.fit(needed),
                    needed.next_power_of_two().max(floor),
                    "floor {floor}, needed {needed}"
                );
                assert!(policy.fit(needed) >= needed);
            }
        }
    }

    #[test]
    fn a_buffer_too_small_is_replaced_under_every_resize() {
        for resize in [Resize::GrowOnly, Resize::ShrinkOversized, Resize::SnapToFit] {
            assert_eq!(ROWS.plan(16, 17, resize), Some(32));
            assert_eq!(ROWS.plan(32, 100, resize), Some(128));
        }
        // Exactly full is not too small.
        assert_eq!(ROWS.plan(32, 32, Resize::GrowOnly), None);
    }

    #[test]
    fn grow_only_never_shrinks() {
        assert_eq!(ROWS.plan(4096, 0, Resize::GrowOnly), None);
        assert_eq!(ROWS.plan(4096, 17, Resize::GrowOnly), None);
    }

    #[test]
    fn at_least_shrinks_from_exactly_the_multiple() {
        // fit(17) = 32: oversized from 128 up.
        assert!(!ROWS.oversized(64, 17));
        assert!(ROWS.oversized(128, 17));
        assert_eq!(ROWS.plan(64, 17, Resize::ShrinkOversized), None);
        assert_eq!(ROWS.plan(128, 17, Resize::ShrinkOversized), Some(32));
        // The floor is what an empty frame is measured against.
        assert!(!ROWS.oversized(32, 0));
        assert!(ROWS.oversized(64, 0));
        assert_eq!(ROWS.plan(64, 0, Resize::ShrinkOversized), Some(16));
    }

    #[test]
    fn more_than_keeps_a_buffer_at_exactly_the_multiple() {
        let policy = CapacityPolicy {
            floor: 16,
            slack: Slack::MoreThan(4),
        };
        assert!(!policy.oversized(128, 17));
        assert!(policy.oversized(129, 17));
        assert!(policy.oversized(256, 17));
        assert_eq!(policy.plan(128, 17, Resize::ShrinkOversized), None);
        assert_eq!(policy.plan(256, 17, Resize::ShrinkOversized), Some(32));
    }

    #[test]
    fn never_is_not_oversized_at_any_capacity() {
        let policy = CapacityPolicy {
            floor: 1,
            slack: Slack::Never,
        };
        assert!(!policy.oversized(usize::MAX, 0));
        assert_eq!(policy.plan(1 << 20, 0, Resize::ShrinkOversized), None);
        assert_eq!(policy.plan(1, 2, Resize::ShrinkOversized), Some(2));
        assert_eq!(policy.plan(0, 0, Resize::GrowOnly), None);
    }

    #[test]
    fn snap_replaces_whatever_is_not_the_fit() {
        // Half too large is within the slack, and still snapped.
        assert!(!ROWS.oversized(64, 17));
        assert_eq!(ROWS.plan(64, 17, Resize::SnapToFit), Some(32));
        assert_eq!(ROWS.plan(32, 17, Resize::SnapToFit), None);
        assert_eq!(ROWS.plan(64, 0, Resize::SnapToFit), Some(16));
        assert_eq!(ROWS.plan(16, 0, Resize::SnapToFit), None);
    }

    #[test]
    fn above_floor_is_strict() {
        assert!(!ROWS.above_floor(16));
        assert!(ROWS.above_floor(17));
        assert!(!ROWS.above_floor(0));
    }

    #[test]
    fn the_shrink_gate_follows_the_window() {
        assert_eq!(Resize::shrink_oversized_if(true), Resize::ShrinkOversized);
        assert_eq!(Resize::shrink_oversized_if(false), Resize::GrowOnly);
    }
}
