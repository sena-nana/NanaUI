//! Raw backend access for NanaUI's own crates.
//!
//! Not part of the contract and not for applications: renderers and hosts
//! outside the framework use the `wgpu-interop` feature, which the boundary
//! check keeps auditable. This module exists because Cargo features unify —
//! if the framework reached WGPU through `wgpu-interop`, every consumer would
//! silently get the escape hatch too.

use crate::{
    FrameContext, GpuContext, GpuDeviceLost, GpuRenderTarget, GpuSubmission, GpuTexture,
    GpuTextureFormat, GpuTextureUsages,
};

/// Framework-only realization helper for renderers that already own the raw
/// device. Public consumers must use `GpuContext::create_resource_layout`.
pub fn logical_layout(
    device: &wgpu::Device,
    generation: crate::DeviceGeneration,
    table: &crate::ResourceTable,
) -> Result<crate::GpuResourceLayout, crate::GpuError> {
    crate::realization::create_resource_layout_raw(device, generation, table)
}

/// Adopt a device the framework requested. Installs the device-lost callback
/// that feeds [`GpuContext::is_lost`].
pub fn adopt_tracking_loss(
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
) -> GpuContext {
    GpuContext::adopt(adapter, device, queue, true)
}

/// Adopt a device someone else owns, including its loss callback.
pub fn adopt(adapter: wgpu::Adapter, device: wgpu::Device, queue: wgpu::Queue) -> GpuContext {
    GpuContext::adopt(adapter, device, queue, false)
}

/// The features a framework device asks `adapter` for so NanaUI's pipeline
/// families can load their precompiled stages: passthrough shaders on DX12
/// (DXIL, `scene_paint::precompiled`) and Metal. Without them every family
/// compiles its WGSL when its pipelines are created, which on DX12 without
/// `dxcompiler.dll` (FXC) takes seconds per stage. Only NanaUI creates
/// passthrough modules, from stages built into the binary; skin and
/// application shaders stay WGSL.
pub fn precompiled_stage_features(adapter: &wgpu::Adapter) -> wgpu::Features {
    if matches!(
        adapter.get_info().backend,
        wgpu::Backend::Dx12 | wgpu::Backend::Metal
    ) {
        adapter.features() & wgpu::Features::PASSTHROUGH_SHADERS
    } else {
        wgpu::Features::empty()
    }
}

pub fn adapter(gpu: &GpuContext) -> &wgpu::Adapter {
    &gpu.inner.adapter
}

pub fn adapter_info(gpu: &GpuContext) -> &wgpu::AdapterInfo {
    &gpu.inner.adapter_info
}

pub fn device(gpu: &GpuContext) -> &wgpu::Device {
    &gpu.inner.device
}

pub fn queue(gpu: &GpuContext) -> &wgpu::Queue {
    &gpu.inner.queue
}

/// Serialize a queue-level operation (such as DXGI surface configure or
/// present on a shared DX12 command queue) against `gpu`'s submission order.
pub fn with_submission_lock<R>(gpu: &GpuContext, f: impl FnOnce() -> R) -> R {
    let _order = gpu
        .inner
        .submission_order
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    f()
}

/// Which swapchain a present is timed as.
#[derive(Clone, Copy)]
pub enum PresentKind {
    /// A window's own swapchain.
    Window,
    /// A native surface on a composition visual.
    Native,
}

/// [`with_submission_lock`] for a present, timing the wait for the lock apart
/// from the present itself: a present that blocks holds the lock meanwhile.
pub fn present_with_submission_lock<R>(
    gpu: &GpuContext,
    kind: PresentKind,
    f: impl FnOnce() -> R,
) -> R {
    use nana_diagnostics::framework::gpu as metrics;
    let asked = std::time::Instant::now();
    let (result, waited, presented) = with_submission_lock(gpu, || {
        let locked = std::time::Instant::now();
        let result = f();
        (result, locked.duration_since(asked), locked.elapsed())
    });
    match kind {
        PresentKind::Window => {
            nana_diagnostics::metric!(metrics::WINDOW_PRESENT_LOCK_WAIT_NS, waited);
            nana_diagnostics::metric!(metrics::WINDOW_PRESENT_NS, presented);
        }
        PresentKind::Native => {
            nana_diagnostics::metric!(metrics::NATIVE_PRESENT_LOCK_WAIT_NS, waited);
            nana_diagnostics::metric!(metrics::NATIVE_PRESENT_NS, presented);
        }
    }
    result
}

/// Record a loss reported outside WGPU's callback (an embedder's own
/// notification).
pub fn mark_lost(gpu: &GpuContext, report: GpuDeviceLost) {
    gpu.mark_lost(report);
}

/// Poll or wait on the device. A lost device is reported as
/// `PollError::DeviceLost` and marks `gpu` lost (see [`GpuContext::poll`]).
pub fn poll(
    gpu: &GpuContext,
    poll_type: wgpu::PollType,
) -> Result<wgpu::PollStatus, wgpu::PollError> {
    gpu.poll_device(poll_type)
}

/// Non-blocking check (with one non-blocking poll when full) for whether
/// `FrameLane::Producer` currently has submission budget available.
pub fn has_producer_budget(gpu: &GpuContext) -> bool {
    gpu.has_producer_budget()
}

pub fn encoder(frame: &mut FrameContext) -> &mut wgpu::CommandEncoder {
    frame.encoder_mut()
}

pub fn transient_registry(
    frame: &FrameContext,
) -> std::sync::Arc<std::sync::Mutex<Vec<(crate::TransientResourceKey, wgpu::Buffer)>>> {
    frame.transient_registry()
}

pub fn submission_index(submission: &GpuSubmission) -> &wgpu::SubmissionIndex {
    &submission.index
}

pub fn texture(texture: &GpuTexture) -> &wgpu::Texture {
    texture.raw()
}

pub fn texture_view(texture: &GpuTexture) -> &wgpu::TextureView {
    texture.raw_view()
}

pub use crate::texture::GpuTextureWeak;

pub fn texture_weak(texture: &GpuTexture) -> GpuTextureWeak {
    texture.weak_handle()
}

pub fn resource_layout(layout: &crate::GpuResourceLayout) -> &wgpu::BindGroupLayout {
    layout.raw()
}

pub fn resource_group(group: &crate::GpuResourceGroup) -> &wgpu::BindGroup {
    &group.bind_group
}

pub fn resource_group_dynamic_offsets(group: &crate::GpuResourceGroup) -> &[u32] {
    group.dynamic_offsets()
}

pub fn wrap_buffer(
    gpu: &GpuContext,
    buffer: wgpu::Buffer,
    size: u64,
    usage: crate::GpuBufferUsages,
) -> crate::GpuBuffer {
    crate::GpuBuffer::wrap_raw(gpu, buffer, size, usage)
}

pub fn wrap_sampler(gpu: &GpuContext, sampler: wgpu::Sampler) -> crate::GpuSampler {
    crate::GpuSampler::wrap_raw(gpu, sampler)
}

pub fn texture_from_wgpu(gpu: &GpuContext, texture: wgpu::Texture) -> GpuTexture {
    GpuTexture::wrap(gpu, texture)
}

pub fn target_view(target: &GpuRenderTarget) -> &wgpu::TextureView {
    &target.view
}

pub fn render_target(
    gpu: &GpuContext,
    view: wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: [u32; 2],
) -> GpuRenderTarget {
    GpuRenderTarget::from_view(gpu, view, format, size)
}

pub const fn format_from_wgpu(format: wgpu::TextureFormat) -> GpuTextureFormat {
    GpuTextureFormat(format)
}

pub const fn format_to_wgpu(format: GpuTextureFormat) -> wgpu::TextureFormat {
    format.to_wgpu()
}

/// Return the format capabilities that WGPU will use for this context. The
/// framework uses this for internal render targets whose format is not tied to
/// the host surface (for example the motion evaluator). Keeping the query here
/// matters when an adapter-specific format table rejects a WebGPU-guaranteed
/// format.
pub fn texture_format_features(
    gpu: &GpuContext,
    format: wgpu::TextureFormat,
) -> Option<wgpu::TextureFormatFeatures> {
    gpu.format_features(format)
}

/// Whether `format` satisfies render-attachment (and optional blend/filter) requirements on `gpu`.
pub fn supports_renderable_format(
    gpu: &GpuContext,
    format: wgpu::TextureFormat,
    blendable: bool,
    filterable: bool,
) -> bool {
    crate::context::format_features_satisfy(
        gpu.format_features(format),
        format,
        blendable,
        filterable,
    )
}

/// Whether `gpu` supports alternate-format texture views (`DownlevelFlags::VIEW_FORMATS`).
pub fn supports_view_formats(gpu: &GpuContext) -> bool {
    gpu.capabilities().supports_view_formats()
}

pub fn usages_to_wgpu(usage: GpuTextureUsages) -> wgpu::TextureUsages {
    usage.to_wgpu()
}

/// Share a real render pipeline across renderers on this context. Keys must
/// identify the complete immutable recipe (format, sample count, shader,
/// layout, material, primitive, blend/depth state and vertex layout).
/// The factory runs only on a miss and must not reenter the policy registry.
pub fn render_pipeline(
    gpu: &GpuContext,
    key: crate::PipelineKey,
    create: impl FnOnce() -> wgpu::RenderPipeline,
) -> Result<wgpu::RenderPipeline, crate::GpuError> {
    gpu.policy().pipeline(key, create)
}

pub fn render_pipeline_state(
    policy: &crate::GpuDeviceState,
    key: crate::PipelineKey,
    create: impl FnOnce() -> wgpu::RenderPipeline,
) -> Result<wgpu::RenderPipeline, crate::GpuError> {
    policy.pipeline(key, create)
}

/// [`render_pipeline_state`] with a fallible factory: a factory error is
/// handed back and never cached, so a later request for `key` compiles again
/// instead of sharing an invalid pipeline.
pub fn try_render_pipeline_state<E>(
    policy: &crate::GpuDeviceState,
    key: crate::PipelineKey,
    create: impl FnOnce() -> Result<wgpu::RenderPipeline, E>,
) -> Result<Result<wgpu::RenderPipeline, E>, crate::GpuError> {
    policy.try_pipeline(key, create)
}

/// The writes a frame submits ahead of its own commands. Renderers record
/// into it instead of calling `queue.write_*`: the frame stages them all
/// through one mapped chunk and copies them in one upload command buffer.
#[derive(Clone)]
pub struct FrameUploadHandle(crate::upload::FrameUploads);

impl std::fmt::Debug for FrameUploadHandle {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FrameUploadHandle")
            .finish_non_exhaustive()
    }
}

impl FrameUploadHandle {
    /// Like `queue.write_buffer`: `offset` 4-aligned, a length that is not
    /// is padded with zeros.
    pub fn write_buffer(&self, target: &wgpu::Buffer, offset: u64, bytes: &[u8]) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_buffer(target, offset, bytes);
    }

    /// Like `queue.write_texture` for mip `mip_level` of a 2D texture:
    /// `rows_per_image` rows of `row_bytes` each, `bytes_per_row` apart.
    #[allow(clippy::too_many_arguments)]
    pub fn write_texture(
        &self,
        target: &wgpu::Texture,
        mip_level: u32,
        origin: wgpu::Origin3d,
        extent: wgpu::Extent3d,
        bytes: &[u8],
        bytes_per_row: u32,
        rows_per_image: u32,
        row_bytes: u32,
    ) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_texture(
                target,
                mip_level,
                origin,
                extent,
                bytes,
                bytes_per_row,
                rows_per_image,
                row_bytes,
            );
    }

    /// A region whose `row_bytes`-long rows `fill(row, dst)` writes in place.
    pub fn write_texture_rows(
        &self,
        target: &wgpu::Texture,
        origin: wgpu::Origin3d,
        extent: wgpu::Extent3d,
        row_bytes: u32,
        fill: impl FnMut(usize, &mut [u8]),
    ) {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write_texture_rows(target, 0, origin, extent, row_bytes, fill);
    }
}

pub fn frame_uploads(frame: &FrameContext) -> FrameUploadHandle {
    FrameUploadHandle(frame.uploads())
}

pub fn acquire_transient_buffer(
    policy: &crate::GpuDeviceState,
    key: &crate::TransientResourceKey,
    device: &wgpu::Device,
    label: &'static str,
    usage: wgpu::BufferUsages,
) -> Result<wgpu::Buffer, crate::GpuError> {
    policy.acquire_transient_buffer(*key, || {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: key.byte_size,
            usage,
            mapped_at_creation: false,
        })
    })
}
