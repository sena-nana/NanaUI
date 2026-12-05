//! DirectComposition swapchain bound to a [`crate::WindowsNativeVisual`].
//!
//! Enables a background GPU producer running on the host's shared
//! [`nana_gpu::GpuContext`] to present directly into a visual beneath NanaUI's
//! UI layer, avoiding per-frame host-texture recomposition and extra UI
//! submits while the UI itself is idle.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use nana_gpu::{__framework, DeviceGeneration, GpuContext, GpuTextureFormat};

use crate::{SurfacePresentMode, WindowsNativeVisual};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSurfaceError {
    /// The swapchain is suboptimal, outdated, or lost and must be reconfigured
    /// on the UI thread before the next frame can be acquired.
    NeedsReconfigure,
    /// Acquiring a backbuffer timed out for this frame.
    Timeout,
    /// The GPU reported out-of-memory while acquiring a backbuffer.
    OutOfMemory,
    /// The surface has not been configured yet.
    Unconfigured,
}

struct PresentedBuffers {
    configure_generation: u64,
    presented: HashSet<u32>,
}

impl PresentedBuffers {
    fn new() -> Self {
        Self {
            configure_generation: 0,
            presented: HashSet::new(),
        }
    }

    fn reset(&mut self) -> u64 {
        self.configure_generation = self.configure_generation.saturating_add(1);
        self.presented.clear();
        self.configure_generation
    }

    fn is_preserved(&self, buffer_index: Option<u32>, backend_preserved: bool) -> bool {
        backend_preserved && buffer_index.is_some_and(|index| self.presented.contains(&index))
    }

    fn mark_presented(&mut self, generation: u64, buffer_index: Option<u32>) {
        if generation == self.configure_generation
            && let Some(index) = buffer_index
        {
            self.presented.insert(index);
        }
    }

    fn discard_unmark_should_reconfigure(
        &mut self,
        generation: u64,
        buffer_index: Option<u32>,
    ) -> bool {
        if generation != self.configure_generation {
            return false;
        }
        if let Some(index) = buffer_index {
            self.presented.remove(&index);
        }
        true
    }
}

struct NativeSurfaceState {
    surface: wgpu::Surface<'static>,
    capabilities: wgpu::SurfaceCapabilities,
    config: Option<wgpu::SurfaceConfiguration>,
    presented_buffers: PresentedBuffers,
}

/// Thread-safe handle to a DirectComposition DXGI swapchain attached to a
/// [`WindowsNativeVisual`].
///
/// The UI thread calls [`Self::configure`] whenever the visual's physical size
/// or format changes (inside `native_content_frame`, so the host's single
/// per-frame `WindowsComposition::commit` publishes `SetContent` atomically).
/// A producer thread clones this handle and calls [`Self::acquire_frame`] and
/// [`Self::present_frame`] directly, serialized against `GpuContext`'s shared
/// DX12 submission lock.
#[derive(Clone)]
pub struct WindowsNativeSurface {
    inner: Arc<Mutex<NativeSurfaceState>>,
    gpu: GpuContext,
    needs_reconfigure: Arc<AtomicBool>,
}

/// An acquired swapchain backbuffer ready to be written on the shared GPU
/// device and presented through [`WindowsNativeSurface::present_frame`].
pub struct WindowsNativeSurfaceFrame {
    surface_texture: wgpu::SurfaceTexture,
    view: wgpu::TextureView,
    size: [u32; 2],
    format: GpuTextureFormat,
    buffer_index: Option<u32>,
    preserved: bool,
    configure_generation: u64,
}

impl WindowsNativeSurfaceFrame {
    pub const fn size(&self) -> [u32; 2] {
        self.size
    }

    pub const fn format(&self) -> GpuTextureFormat {
        self.format
    }

    /// Swapchain backbuffer index reported by the backend, if available.
    pub const fn buffer_index(&self) -> Option<u32> {
        self.buffer_index
    }

    /// Whether DXGI backbuffer contents from the previous presented frame are
    /// preserved (false on the first frame after `configure`, where DXGI
    /// requires a full-frame `Present` without dirty rects).
    pub const fn preserved(&self) -> bool {
        self.preserved
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu_texture(&self) -> &wgpu::Texture {
        &self.surface_texture.texture
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu_view(&self) -> &wgpu::TextureView {
        &self.view
    }
}

impl WindowsNativeSurface {
    pub(crate) fn create(
        instance: &wgpu::Instance,
        gpu: GpuContext,
        visual: &WindowsNativeVisual,
    ) -> Result<Self, String> {
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(
                visual.as_raw(),
            ))
        }
        .map_err(|error| format!("create composition native surface: {error}"))?;
        let capabilities = surface.get_capabilities(__framework::adapter(&gpu));
        if !capabilities
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            return Err("composition native surface does not support premultiplied alpha".into());
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(NativeSurfaceState {
                surface,
                capabilities,
                config: None,
                presented_buffers: PresentedBuffers::new(),
            })),
            gpu,
            needs_reconfigure: Arc::new(AtomicBool::new(true)),
        })
    }

    /// Configures or resizes the swapchain on the UI thread.
    ///
    /// Returns `Ok(true)` when the swapchain was reconfigured and `visual` was
    /// marked dirty for the host's per-frame composition commit, or `Ok(false)`
    /// when the current configuration already matched.
    pub fn configure(
        &self,
        visual: &WindowsNativeVisual,
        width: u32,
        height: u32,
        format: GpuTextureFormat,
        present_mode: SurfacePresentMode,
    ) -> Result<bool, String> {
        if width == 0 || height == 0 {
            return Err("native surface dimensions must be non-zero".into());
        }
        let wgpu_format = __framework::format_to_wgpu(format);
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if !state.capabilities.formats.contains(&wgpu_format) {
            return Err(format!(
                "composition native surface does not support format {wgpu_format:?}"
            ));
        }
        let requested_mode = present_mode.to_wgpu();
        let resolved_mode = if state.capabilities.present_modes.contains(&requested_mode) {
            requested_mode
        } else {
            wgpu::PresentMode::Fifo
        };
        let needs = self.needs_reconfigure.load(Ordering::Acquire);
        if !needs
            && let Some(existing) = state.config.as_ref()
            && existing.width == width
            && existing.height == height
            && existing.format == wgpu_format
            && existing.present_mode == resolved_mode
        {
            return Ok(false);
        }
        let usage = state.capabilities.usages
            & (wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::COPY_SRC);
        let color_space = match wgpu_format {
            wgpu::TextureFormat::Rgba16Float => wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
            _ => wgpu::SurfaceColorSpace::Srgb,
        };
        let config = wgpu::SurfaceConfiguration {
            usage,
            format: wgpu_format,
            width,
            height,
            present_mode: resolved_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: Vec::new(),
            color_space,
        };
        __framework::with_submission_lock(&self.gpu, || {
            state
                .surface
                .configure(__framework::device(&self.gpu), &config);
        });
        state.config = Some(config);
        state.presented_buffers.reset();
        self.needs_reconfigure.store(false, Ordering::Release);
        visual.mark_content_changed();
        Ok(true)
    }

    pub fn configured_spec(&self) -> Option<(u32, u32, GpuTextureFormat)> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state
            .config
            .as_ref()
            .map(|c| (c.width, c.height, __framework::format_from_wgpu(c.format)))
    }

    pub fn needs_reconfigure(&self) -> bool {
        self.needs_reconfigure.load(Ordering::Acquire)
    }

    pub fn device_generation(&self) -> DeviceGeneration {
        self.gpu.generation()
    }

    pub fn supports_format(&self, format: GpuTextureFormat) -> bool {
        let wgpu_format = __framework::format_to_wgpu(format);
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        state.capabilities.formats.contains(&wgpu_format)
    }

    /// Acquires the next backbuffer if the swapchain is currently configured
    /// for `(expected_width, expected_height, expected_format)`.
    ///
    /// Returns `Ok(None)` without blocking when the swapchain has not caught
    /// up to a resize/format change yet.
    pub fn acquire_frame(
        &self,
        expected_width: u32,
        expected_height: u32,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<WindowsNativeSurfaceFrame>, NativeSurfaceError> {
        self.acquire_frame_inner(Some((expected_width, expected_height)), expected_format)
    }

    /// Acquires the next backbuffer for `expected_format` regardless of the
    /// swapchain's current dimensions, allowing a caller with a scaling blit
    /// pass to present smoothly during live window resize.
    pub fn acquire_current_frame(
        &self,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<WindowsNativeSurfaceFrame>, NativeSurfaceError> {
        self.acquire_frame_inner(None, expected_format)
    }

    fn acquire_frame_inner(
        &self,
        expected_size: Option<(u32, u32)>,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<WindowsNativeSurfaceFrame>, NativeSurfaceError> {
        let state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let Some(config) = state.config.as_ref() else {
            return Err(NativeSurfaceError::Unconfigured);
        };
        if self.needs_reconfigure.load(Ordering::Acquire) {
            return Err(NativeSurfaceError::NeedsReconfigure);
        }
        let expected_wgpu = __framework::format_to_wgpu(expected_format);
        if config.format != expected_wgpu {
            return Ok(None);
        }
        if let Some((expected_width, expected_height)) = expected_size
            && (config.width != expected_width || config.height != expected_height)
        {
            return Ok(None);
        }
        let surface_texture = match state.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.needs_reconfigure.store(true, Ordering::Release);
                frame
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.needs_reconfigure.store(true, Ordering::Release);
                return Err(NativeSurfaceError::NeedsReconfigure);
            }
            wgpu::CurrentSurfaceTexture::Timeout => return Err(NativeSurfaceError::Timeout),
            wgpu::CurrentSurfaceTexture::Occluded => return Ok(None),
            wgpu::CurrentSurfaceTexture::Validation => {
                self.needs_reconfigure.store(true, Ordering::Release);
                return Err(NativeSurfaceError::NeedsReconfigure);
            }
        };
        let buffer_index = surface_texture.buffer_index();
        let preserved = state
            .presented_buffers
            .is_preserved(buffer_index, surface_texture.preserved());
        let configure_generation = state.presented_buffers.configure_generation;
        let view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        Ok(Some(WindowsNativeSurfaceFrame {
            surface_texture,
            view,
            size: [config.width, config.height],
            format: expected_format,
            buffer_index,
            preserved,
            configure_generation,
        }))
    }

    /// Presents `frame` on the shared DX12 command queue, using DXGI `Present1`
    /// dirty rectangles when `frame.preserved()` is true and `damage_rect` is
    /// a valid non-empty rectangle within the surface bounds.
    pub fn present_frame(&self, frame: WindowsNativeSurfaceFrame, damage_rect: Option<[u32; 4]>) {
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let valid_damage = frame
            .preserved
            .then_some(damage_rect)
            .flatten()
            .and_then(|rect| clamp_damage_rect(rect, frame.size));
        let buffer_index = frame.buffer_index;
        let configure_generation = frame.configure_generation;
        __framework::with_submission_lock(&self.gpu, || {
            let queue = __framework::queue(&self.gpu);
            if let Some(rect) = valid_damage {
                queue.present_with_damage(frame.surface_texture, &[rect]);
            } else {
                queue.present(frame.surface_texture);
            }
        });
        state
            .presented_buffers
            .mark_presented(configure_generation, buffer_index);
    }

    /// Abandons an acquired frame without presenting it and flags the
    /// swapchain for reconfiguration on the next UI sync if `frame` belongs to
    /// the current configure generation.
    pub fn discard_frame(&self, frame: WindowsNativeSurfaceFrame) {
        let configure_generation = frame.configure_generation;
        let buffer_index = frame.buffer_index;
        drop(frame);
        let mut state = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if state
            .presented_buffers
            .discard_unmark_should_reconfigure(configure_generation, buffer_index)
        {
            self.needs_reconfigure.store(true, Ordering::Release);
        }
    }
}

fn clamp_damage_rect(rect: [u32; 4], size: [u32; 2]) -> Option<[u32; 4]> {
    let [x, y, w, h] = rect;
    let [sw, sh] = size;
    if sw == 0 || sh == 0 || w == 0 || h == 0 || x >= sw || y >= sh {
        return None;
    }
    let cw = w.min(sw - x);
    let ch = h.min(sh - y);
    (cw > 0 && ch > 0).then_some([x, y, cw, ch])
}

#[cfg(test)]
mod tests {
    use super::clamp_damage_rect;

    #[test]
    fn damage_rect_clamping_handles_bounds_and_empty_rects() {
        assert_eq!(
            clamp_damage_rect([10, 20, 100, 50], [200, 100]),
            Some([10, 20, 100, 50])
        );
        assert_eq!(
            clamp_damage_rect([180, 90, 100, 50], [200, 100]),
            Some([180, 90, 20, 10])
        );
        assert_eq!(clamp_damage_rect([200, 10, 20, 20], [200, 100]), None);
        assert_eq!(clamp_damage_rect([10, 10, 0, 20], [200, 100]), None);
    }

    #[test]
    fn presented_buffers_tracks_each_backbuffer_index_per_configure_generation() {
        let mut buffers = super::PresentedBuffers::new();
        let gen1 = buffers.reset();
        assert!(!buffers.is_preserved(Some(0), true));
        assert!(!buffers.is_preserved(Some(1), true));
        assert!(!buffers.is_preserved(None, true));

        buffers.mark_presented(gen1, Some(0));
        assert!(buffers.is_preserved(Some(0), true));
        assert!(!buffers.is_preserved(Some(0), false));
        assert!(!buffers.is_preserved(Some(1), true));
        assert!(!buffers.is_preserved(None, true));

        buffers.mark_presented(gen1, Some(1));
        assert!(buffers.is_preserved(Some(1), true));

        // Stale generation from an older swapchain configure must not mark new generation.
        let gen2 = buffers.reset();
        assert!(!buffers.is_preserved(Some(0), true));
        assert!(!buffers.is_preserved(Some(1), true));
        buffers.mark_presented(gen1, Some(0));
        assert!(!buffers.is_preserved(Some(0), true));
        buffers.mark_presented(gen2, Some(0));
        assert!(buffers.is_preserved(Some(0), true));

        assert!(buffers.discard_unmark_should_reconfigure(gen2, Some(0)));
        assert!(
            !buffers.is_preserved(Some(0), true),
            "discarded slot must not remain in presented_buffers"
        );
    }

    #[test]
    fn discard_unmark_should_reconfigure_ignores_stale_generation() {
        let mut buffers = super::PresentedBuffers::new();
        let gen1 = buffers.reset();
        buffers.mark_presented(gen1, Some(0));
        let gen2 = buffers.reset();
        buffers.mark_presented(gen2, Some(0));

        assert!(
            !buffers.discard_unmark_should_reconfigure(gen1, Some(0)),
            "stale generation discard must not flag needs_reconfigure"
        );
        assert!(
            buffers.is_preserved(Some(0), true),
            "stale generation discard must not unmark newer generation slot"
        );
        assert!(
            buffers.discard_unmark_should_reconfigure(gen2, Some(0)),
            "current generation discard must flag needs_reconfigure"
        );
        assert!(!buffers.is_preserved(Some(0), true));
    }
}
