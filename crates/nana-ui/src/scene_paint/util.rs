//! Shared housekeeping helpers for `scene_paint` pipelines.

use crate::gpu_work::ManagedBuffer;

/// Consecutive idle frames before oversized or unused GPU scratch buffers and
/// textures shrink back to their steady-state footprint.
pub(super) const SHRINK_IDLE_FRAMES: u32 = 120;

/// Tracks consecutive idle frames for deferred GPU resource shrinking.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct IdleDecay {
    frames: u32,
}

impl IdleDecay {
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

    pub(super) fn as_entire_binding(&self) -> wgpu::BindingResource<'_> {
        self.buffer.as_entire_binding()
    }

    /// Upload `bytes` only when the buffer has never been written or its bytes
    /// differ from the last uploaded shadow copy.
    pub(super) fn write_if_changed(
        &mut self,
        queue: &wgpu::Queue,
        gpu_work: Option<&crate::gpu_work::GpuWorkSink>,
        bytes: &[u8; N],
    ) -> bool {
        if !self.dirty && &self.shadow == bytes {
            return false;
        }
        if let Some(work) = gpu_work {
            work.write_buffer(queue, &self.buffer, 0, bytes);
        } else {
            queue.write_buffer(&self.buffer, 0, bytes);
        }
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
}
