//! Observed GPU work for frame instrumentation and Issue #8 counters.
//!
//! Values are recorded only on a real encode/submit path. CPU-only paths
//! never construct this sink, so GPU fields stay `None`.

use std::cell::RefCell;
use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use nana_gpu::{GpuContext, GpuDeviceState, TransientResourceKey};
use nana_ui_core::FrameStage;
pub use nana_ui_core::GpuWorkObservation;
use nana_ui_runtime::FrameProfiler;

/// What mirroring a window's scene into the platform compositor has cost since
/// the host started.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CompositionWork {
    pub native_content: crate::NativeContentWork,
    pub commits: usize,
    pub tree_mutations: usize,
    pub native_chrome_writes: usize,
}

pub(crate) type TransientBufferRegistry = Arc<Mutex<Vec<(TransientResourceKey, wgpu::Buffer)>>>;

/// What a sink needs from the frame it records into.
pub(crate) struct FrameLink {
    pub(crate) transient_registry: TransientBufferRegistry,
    pub(crate) uploads: nana_gpu::__framework::FrameUploadHandle,
}

impl FrameLink {
    pub(crate) fn of(frame: &nana_gpu::FrameContext) -> Self {
        Self {
            transient_registry: nana_gpu::__framework::transient_registry(frame),
            uploads: nana_gpu::__framework::frame_uploads(frame),
        }
    }
}

#[derive(Debug)]
pub(crate) struct ManagedBuffer(Option<wgpu::Buffer>);

impl ManagedBuffer {
    pub(crate) fn new(buffer: wgpu::Buffer) -> Self {
        Self(Some(buffer))
    }

    fn take(&mut self) -> wgpu::Buffer {
        self.0.take().expect("managed buffer slot is populated")
    }

    fn put(&mut self, buffer: wgpu::Buffer) {
        debug_assert!(self.0.is_none());
        self.0 = Some(buffer);
    }
}

impl Deref for ManagedBuffer {
    type Target = wgpu::Buffer;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref().expect("managed buffer slot is populated")
    }
}

impl DerefMut for ManagedBuffer {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0.as_mut().expect("managed buffer slot is populated")
    }
}

/// What a sink was asked to do to a renderer's buffer, in the order it was
/// asked: what a test compares frame against frame when the bytes alone
/// would not tell two writes from one.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BufferEvent {
    /// A persistent buffer was replaced by one `size` bytes long.
    Replace { label: &'static str, size: u64 },
    /// `len` bytes were written at `offset` of a buffer with this usage and
    /// size.
    Write {
        usage: wgpu::BufferUsages,
        size: u64,
        offset: u64,
        len: usize,
    },
}

/// Shared accumulator for one Scene/WGPU frame.
#[derive(Debug, Default)]
pub struct GpuWorkSink {
    work: RefCell<GpuWorkObservation>,
    policy: Option<GpuDeviceState>,
    gpu: Option<GpuContext>,
    transient_registry: Option<TransientBufferRegistry>,
    /// The frame's upload recorder. Without one (tests, offscreen encoders)
    /// writes go straight to the queue.
    uploads: Option<nana_gpu::__framework::FrameUploadHandle>,
    #[cfg(test)]
    buffer_events: RefCell<Vec<BufferEvent>>,
}

impl GpuWorkSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_policy(policy: &GpuDeviceState) -> Self {
        Self {
            work: RefCell::new(GpuWorkObservation::default()),
            policy: Some(policy.clone()),
            gpu: None,
            transient_registry: None,
            uploads: None,
            #[cfg(test)]
            buffer_events: RefCell::default(),
        }
    }

    pub fn with_gpu(gpu: &GpuContext) -> Self {
        Self {
            work: RefCell::new(GpuWorkObservation::default()),
            policy: Some(gpu.policy().clone()),
            gpu: Some(gpu.clone()),
            transient_registry: None,
            uploads: None,
            #[cfg(test)]
            buffer_events: RefCell::default(),
        }
    }

    /// A sink bound to one frame: pooled buffers are held until its
    /// submission completes and writes go through its upload recorder.
    pub(crate) fn with_frame(gpu: &GpuContext, frame: Option<FrameLink>) -> Self {
        let (transient_registry, uploads) = frame.map_or((None, None), |frame| {
            (Some(frame.transient_registry), Some(frame.uploads))
        });
        Self {
            work: RefCell::new(GpuWorkObservation::default()),
            policy: Some(gpu.policy().clone()),
            gpu: Some(gpu.clone()),
            transient_registry,
            uploads,
            #[cfg(test)]
            buffer_events: RefCell::default(),
        }
    }

    /// Replace a persistent renderer buffer through the policy pool. The old
    /// buffer is held by the current frame and returned only after submission
    /// completion (or immediately when the frame is discarded).
    pub(crate) fn replace_buffer(
        &self,
        device: &wgpu::Device,
        slot: &mut ManagedBuffer,
        size: u64,
        usage: wgpu::BufferUsages,
        label: &'static str,
    ) {
        #[cfg(test)]
        self.buffer_events
            .borrow_mut()
            .push(BufferEvent::Replace { label, size });
        // The slot owns the buffer through Option, so a failed allocation or
        // unwind can never leave an uninitialized WGPU object behind.
        let old = slot.take();
        let Some(gpu) = &self.gpu else {
            let next = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            });
            slot.put(next);
            drop(old);
            return;
        };
        let Some(registry) = &self.transient_registry else {
            // A sink not bound to a FrameContext cannot prove queue
            // completion, so it must not acquire or recycle a pooled buffer.
            let next = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            });
            slot.put(next);
            drop(old);
            return;
        };
        let key = TransientResourceKey::buffer(gpu.generation(), usage.bits(), size);
        let next = nana_gpu::__framework::acquire_transient_buffer(
            gpu.policy(),
            &key,
            device,
            label,
            usage,
        );
        let next = if let Ok(next) = next {
            registry
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((key, old));
            next
        } else {
            let next = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            });
            drop(old);
            next
        };
        slot.put(next);
    }

    /// Write `bytes` into `target` at `offset`, as `queue.write_buffer`
    /// would: in a frame, through its upload recorder, which stages every
    /// write of the frame in one chunk and copies them ahead of it.
    pub(crate) fn write_buffer(
        &self,
        queue: &wgpu::Queue,
        target: &wgpu::Buffer,
        offset: u64,
        bytes: &[u8],
    ) {
        #[cfg(test)]
        self.buffer_events.borrow_mut().push(BufferEvent::Write {
            usage: target.usage(),
            size: target.size(),
            offset,
            len: bytes.len(),
        });
        if let Some(uploads) = &self.uploads {
            uploads.write_buffer(target, offset, bytes);
        } else if bytes
            .len()
            .is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT as usize)
        {
            queue.write_buffer(target, offset, bytes);
        } else {
            let mut padded = bytes.to_vec();
            padded.resize(bytes.len().next_multiple_of(4), 0);
            queue.write_buffer(target, offset, &padded);
        }
        self.count_upload(bytes.len());
    }

    /// Write a region of mip 0 of `texture`, as `queue.write_texture` would.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn write_texture(
        &self,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        origin: [u32; 3],
        bytes: &[u8],
        bytes_per_row: u32,
        rows_per_image: u32,
        extent: [u32; 3],
    ) {
        self.write_texture_region(
            queue,
            texture,
            0,
            origin,
            bytes,
            bytes_per_row,
            rows_per_image,
            extent,
        );
    }

    /// Write the whole of mip `mip_level` of `texture`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn write_texture_level(
        &self,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        mip_level: u32,
        bytes: &[u8],
        bytes_per_row: u32,
        rows_per_image: u32,
        extent: [u32; 3],
    ) {
        self.write_texture_region(
            queue,
            texture,
            mip_level,
            [0, 0, 0],
            bytes,
            bytes_per_row,
            rows_per_image,
            extent,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn write_texture_region(
        &self,
        queue: &wgpu::Queue,
        texture: &wgpu::Texture,
        mip_level: u32,
        origin: [u32; 3],
        bytes: &[u8],
        bytes_per_row: u32,
        rows_per_image: u32,
        extent: [u32; 3],
    ) {
        let origin = wgpu::Origin3d {
            x: origin[0],
            y: origin[1],
            z: origin[2],
        };
        let extent = wgpu::Extent3d {
            width: extent[0],
            height: extent[1],
            depth_or_array_layers: extent[2],
        };
        if let Some(uploads) = &self.uploads {
            let texel = texture.format().block_copy_size(None).unwrap_or(4);
            uploads.write_texture(
                texture,
                mip_level,
                origin,
                extent,
                bytes,
                bytes_per_row,
                rows_per_image,
                extent.width * texel,
            );
        } else {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture,
                    mip_level,
                    origin,
                    aspect: wgpu::TextureAspect::All,
                },
                bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(rows_per_image),
                },
                extent,
            );
        }
        self.count_upload(bytes.len());
    }

    fn count_upload(&self, bytes: usize) {
        self.work.borrow_mut().record_upload(bytes);
        if let Some(policy) = &self.policy {
            policy.record_upload(bytes as u64);
        }
    }

    /// Count bytes a renderer uploaded without going through this sink.
    pub fn record_upload(&self, bytes: usize) {
        self.count_upload(bytes);
    }

    pub fn record_realloc(&self) {
        self.work.borrow_mut().record_realloc();
        if let Some(policy) = &self.policy {
            policy.record_reallocation();
        }
    }

    pub fn record_batch_rebuild(&self) {
        self.work.borrow_mut().record_batch_rebuild();
    }

    pub fn record_draw_batch(&self) {
        self.work.borrow_mut().record_draw_batch();
    }

    pub fn record_draw_call(&self) {
        self.work.borrow_mut().record_draw_call();
    }

    pub fn snapshot(&self) -> GpuWorkObservation {
        *self.work.borrow()
    }

    /// Every buffer replacement and write so far, oldest first.
    #[cfg(test)]
    pub(crate) fn buffer_events(&self) -> Vec<BufferEvent> {
        self.buffer_events.borrow().clone()
    }
}

/// Stage timings a GPU host measured while encoding/submitting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GpuStageTimings {
    pub batch: Duration,
    pub gpu_upload: Duration,
    pub encode: Duration,
    pub submit: Duration,
}

impl GpuStageTimings {
    /// Fold host-measured GPU stages onto a FrameProfiler.
    ///
    /// Runtime-only hosts must call [`FrameProfiler::mark_runtime_unsupported`]
    /// instead and never invent these durations.
    pub fn record_on(self, profiler: &mut FrameProfiler) {
        profiler.record(FrameStage::Batch, self.batch);
        profiler.record(FrameStage::GpuUpload, self.gpu_upload);
        profiler.record(FrameStage::Encode, self.encode);
        profiler.record(FrameStage::Submit, self.submit);
    }
}

/// Whether replacing a buffer is one [`GpuWorkSink::record_realloc`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Realloc {
    /// It is, when the frame has a sink.
    Recorded,
    /// It is not: the sink never hears of this buffer's replacements, or
    /// hears of them from the caller in its own unit.
    Unrecorded,
}

/// What a renderer's persistent buffer is whatever its capacity: one label and one usage
/// for every allocation of it, and the bytes one unit of capacity takes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BufferKind {
    label: &'static str,
    usage: wgpu::BufferUsages,
    stride: u64,
}

impl BufferKind {
    pub(crate) const fn new(label: &'static str, usage: wgpu::BufferUsages, stride: u64) -> Self {
        Self {
            label,
            usage,
            stride,
        }
    }

    /// A vertex buffer the painter writes.
    pub(crate) const fn vertex(label: &'static str, stride: u64) -> Self {
        Self::new(label, wgpu::BufferUsages::VERTEX, stride)
            .with_usage(wgpu::BufferUsages::COPY_DST)
    }

    /// An index buffer the painter writes.
    pub(crate) const fn index(label: &'static str, stride: u64) -> Self {
        Self::new(label, wgpu::BufferUsages::INDEX, stride).with_usage(wgpu::BufferUsages::COPY_DST)
    }

    /// A storage buffer the painter writes.
    pub(crate) const fn storage(label: &'static str, stride: u64) -> Self {
        Self::new(label, wgpu::BufferUsages::STORAGE, stride)
            .with_usage(wgpu::BufferUsages::COPY_DST)
    }

    /// A uniform buffer the painter writes.
    pub(crate) const fn uniform(label: &'static str, stride: u64) -> Self {
        Self::new(label, wgpu::BufferUsages::UNIFORM, stride)
            .with_usage(wgpu::BufferUsages::COPY_DST)
    }

    pub(crate) const fn with_usage(mut self, usage: wgpu::BufferUsages) -> Self {
        self.usage = self.usage.union(usage);
        self
    }

    const fn size(&self, capacity: usize) -> u64 {
        capacity as u64 * self.stride
    }

    fn descriptor(&self, capacity: usize) -> wgpu::BufferDescriptor<'static> {
        wgpu::BufferDescriptor {
            label: Some(self.label),
            size: self.size(capacity),
            usage: self.usage,
            mapped_at_creation: false,
        }
    }

    /// The buffer's first allocation, `capacity` units long.
    pub(crate) fn create(&self, device: &wgpu::Device, capacity: usize) -> ManagedBuffer {
        ManagedBuffer::new(device.create_buffer(&self.descriptor(capacity)))
    }

    /// Put a buffer `capacity` units long in `slot`. Nothing is carried over:
    /// the caller owes the new buffer every byte, and whatever names the old
    /// one (bind groups, epochs, CPU mirrors of its contents) is stale.
    ///
    /// With a sink the replacement goes through
    /// [`GpuWorkSink::replace_buffer`], which keeps the old buffer for as
    /// long as the sink's frame may still use it; without one the old buffer
    /// is dropped here and nothing is counted.
    pub(crate) fn replace(
        &self,
        device: &wgpu::Device,
        work: Option<&GpuWorkSink>,
        slot: &mut ManagedBuffer,
        capacity: usize,
        realloc: Realloc,
    ) {
        let Some(work) = work else {
            *slot = self.create(device, capacity);
            return;
        };
        work.replace_buffer(device, slot, self.size(capacity), self.usage, self.label);
        if realloc == Realloc::Recorded {
            work.record_realloc();
        }
    }
}

#[cfg(test)]
mod buffer_kind_tests {
    use super::*;

    #[test]
    fn a_kind_sizes_a_capacity_by_its_stride() {
        let kind = BufferKind::storage("test", 48);
        assert_eq!(kind.size(16), 768);
        assert_eq!(
            kind.usage,
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST
        );
        let descriptor = BufferKind::new("bytes", wgpu::BufferUsages::COPY_SRC, 1)
            .with_usage(wgpu::BufferUsages::COPY_DST)
            .descriptor(65_536);
        assert_eq!(descriptor.size, 65_536);
        assert_eq!(descriptor.label, Some("bytes"));
        assert_eq!(
            descriptor.usage,
            wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST
        );
        assert!(!descriptor.mapped_at_creation);
    }
}
