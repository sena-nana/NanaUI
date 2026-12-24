//! Swapchain bound to a [`NativeVisual`]: a DirectComposition visual on
//! Windows, a `CAMetalLayer` on macOS.
//!
//! Enables a background GPU producer running on the host's shared
//! [`nana_gpu::GpuContext`] to present directly into a visual beneath NanaUI's
//! UI layer, avoiding per-frame host-texture recomposition and extra UI
//! submits while the UI itself is idle.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use nana_gpu::{__framework, DeviceGeneration, GpuContext, GpuTextureFormat};

use crate::SurfacePresentMode;

/// The platform's visual below the UI that a [`NativeSurface`] draws into.
#[cfg(target_os = "windows")]
pub type NativeVisual = nana_window::composition::WindowsNativeVisual;
/// The platform's visual below the UI that a [`NativeSurface`] draws into.
#[cfg(target_os = "macos")]
pub type NativeVisual = nana_window::native_layer::MacosNativeVisual;

/// How the compositor reads the surface's alpha. Both read an 8-bit surface
/// as encoded colour times alpha; Metal only names it differently.
const ALPHA_MODE: wgpu::CompositeAlphaMode = if cfg!(target_os = "macos") {
    wgpu::CompositeAlphaMode::PostMultiplied
} else {
    wgpu::CompositeAlphaMode::PreMultiplied
};

const RECONFIGURE_WAIT_BUDGET: Duration = Duration::from_millis(50);

/// How long a producer skips frames for want of a frame-latency signal before
/// an acquire waits for it as any swapchain does. A frame acquired and then
/// discarded consumes its signal and no present gives it back, so a surface
/// that only ever skipped could stay frozen.
const STARVED_LIMIT: Duration = Duration::from_secs(1);

/// Result of [`NativeSurface::configure_with_status`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSurfaceConfigureStatus {
    /// Swapchain already matched the requested configuration; nothing changed.
    Unchanged,
    /// Swapchain was reconfigured and the visual was marked dirty.
    Configured,
    /// A producer thread still holds an acquired backbuffer past the bounded
    /// wait budget; reconfiguration was deferred without failing the frame.
    Deferred,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeSurfaceError {
    /// The swapchain is suboptimal, outdated, or lost and must be reconfigured
    /// on the UI thread before the next frame can be acquired.
    NeedsReconfigure,
    /// Acquiring a backbuffer timed out for this frame.
    Timeout,
    /// The compositor still holds every frame the swapchain may queue. Skip
    /// this frame and try again later; nothing is wrong with the surface.
    /// Only Windows can tell; macOS waits up to about a refresh instead.
    NoFrameRoom,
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

struct FlightState<T> {
    frame_in_flight: bool,
    reconfigure_waiters: usize,
    presented_buffers: PresentedBuffers,
    backend: T,
}

trait FlightRelease: Send + Sync {
    fn release_discarded(&self, generation: u64, buffer_index: Option<u32>);
}

struct SurfaceCoordinator<T> {
    state: Mutex<FlightState<T>>,
    frame_released: Condvar,
    needs_reconfigure: AtomicBool,
}

impl<T> SurfaceCoordinator<T> {
    fn new(backend: T, needs_reconfigure: bool) -> Self {
        Self {
            state: Mutex::new(FlightState {
                frame_in_flight: false,
                reconfigure_waiters: 0,
                presented_buffers: PresentedBuffers::new(),
                backend,
            }),
            frame_released: Condvar::new(),
            needs_reconfigure: AtomicBool::new(needs_reconfigure),
        }
    }

    /// Acquire-side gate check. Call while holding `self.state` BEFORE invoking
    /// `get_current_texture()`. Never permits acquiring a second frame while one
    /// is already in flight or while the UI thread is waiting to reconfigure.
    fn acquire_gate(&self, state: &FlightState<T>) -> Result<(), NativeSurfaceError> {
        if state.frame_in_flight {
            return Err(NativeSurfaceError::Timeout);
        }
        if state.reconfigure_waiters > 0 || self.needs_reconfigure.load(Ordering::Acquire) {
            return Err(NativeSurfaceError::NeedsReconfigure);
        }
        Ok(())
    }

    /// Marks the swapchain as idle if `frame_in_flight` has cleared within
    /// `budget`; returns `Ok(true)` if ready to configure now, or `Ok(false)`
    /// (`Deferred`) when timed out while a frame is still held.
    fn wait_idle_for_configure<'a>(
        &'a self,
        mut state: std::sync::MutexGuard<'a, FlightState<T>>,
        budget: Duration,
    ) -> (std::sync::MutexGuard<'a, FlightState<T>>, bool) {
        if !state.frame_in_flight {
            return (state, true);
        }
        state.reconfigure_waiters = state.reconfigure_waiters.saturating_add(1);
        let mut guard = WaiterDecrement {
            coordinator: self,
            active: true,
        };
        let deadline = Instant::now() + budget;
        while state.frame_in_flight {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let remaining = deadline - now;
            let (next_state, wait_result) = self
                .frame_released
                .wait_timeout(state, remaining)
                .unwrap_or_else(|e| e.into_inner());
            state = next_state;
            if wait_result.timed_out() && state.frame_in_flight {
                break;
            }
        }
        state.reconfigure_waiters = state.reconfigure_waiters.saturating_sub(1);
        guard.active = false;
        let idle = !state.frame_in_flight;
        if !idle {
            self.needs_reconfigure.store(true, Ordering::Release);
        }
        (state, idle)
    }
}

struct WaiterDecrement<'a, T> {
    coordinator: &'a SurfaceCoordinator<T>,
    active: bool,
}

impl<T> Drop for WaiterDecrement<'_, T> {
    fn drop(&mut self) {
        if self.active {
            let mut state = self
                .coordinator
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            state.reconfigure_waiters = state.reconfigure_waiters.saturating_sub(1);
            self.active = false;
        }
    }
}

impl<T: Send + Sync> FlightRelease for SurfaceCoordinator<T> {
    fn release_discarded(&self, generation: u64, buffer_index: Option<u32>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state
            .presented_buffers
            .discard_unmark_should_reconfigure(generation, buffer_index)
        {
            self.needs_reconfigure.store(true, Ordering::Release);
        }
        state.frame_in_flight = false;
        self.frame_released.notify_all();
    }
}

struct FrameLease {
    coordinator: Arc<dyn FlightRelease>,
    configure_generation: u64,
    buffer_index: Option<u32>,
    active: bool,
}

impl FrameLease {
    fn disarm<T>(&mut self, state: &mut FlightState<T>, notify: &Condvar) {
        if self.active {
            self.active = false;
            state.frame_in_flight = false;
            notify.notify_all();
        }
    }
}

struct NativeSurfaceBackend {
    surface: wgpu::Surface<'static>,
    capabilities: wgpu::SurfaceCapabilities,
    config: Option<wgpu::SurfaceConfiguration>,
    /// Since when every acquire found no frame room.
    starved_since: Option<Instant>,
}

impl NativeSurfaceBackend {
    /// Whether the next frame may be acquired without waiting for the
    /// compositor.
    fn take_frame_room(&self) -> bool {
        #[cfg(target_os = "windows")]
        {
            // SAFETY: the hal surface is only used for this call, while
            // `self.surface` keeps it alive. A failed wait is the swapchain's
            // problem; the acquire reports it.
            unsafe { self.surface.as_hal::<wgpu::hal::api::Dx12>() }.is_none_or(|surface| {
                surface
                    .reserve_frame_latency(Duration::ZERO)
                    .unwrap_or(true)
            })
        }
        // Core Animation does not say whether a drawable is free. Counting
        // them by their presented handlers deadlocks: a drawable another one
        // replaced before it was shown reports only once a later one is
        // shown, and with none left to acquire that never comes. `nextDrawable`
        // itself hands one back within about a refresh.
        #[cfg(target_os = "macos")]
        {
            true
        }
    }
}

/// Whether to acquire now: with room, or after [`STARVED_LIMIT`] without any.
fn may_acquire(room: bool, starved_since: &mut Option<Instant>, now: Instant) -> bool {
    if room {
        *starved_since = None;
        return true;
    }
    if now.duration_since(*starved_since.get_or_insert(now)) < STARVED_LIMIT {
        return false;
    }
    *starved_since = None;
    true
}

/// Thread-safe handle to a swapchain attached to a [`NativeVisual`].
///
/// The UI thread calls [`Self::configure_with_status`] (or [`Self::configure`])
/// whenever the visual's physical size or format changes (inside
/// the native-content callback, so on Windows the host's single per-frame
/// `WindowsComposition::commit` publishes `SetContent` atomically).
/// A producer thread clones this handle and calls [`Self::acquire_frame`] and
/// [`Self::present_frame`] directly, serialized against `GpuContext`'s shared
/// submission lock and synchronized against concurrent UI reconfigurations.
#[derive(Clone)]
pub struct NativeSurface {
    coordinator: Arc<SurfaceCoordinator<NativeSurfaceBackend>>,
    gpu: GpuContext,
}

/// An acquired swapchain backbuffer ready to be written on the shared GPU
/// device and presented through [`NativeSurface::present_frame`].
pub struct NativeSurfaceFrame {
    // Dropped strictly before `surface_texture` so DX12/wgpu-core releases the
    // view before dropping or presenting the swapchain output.
    view: Option<wgpu::TextureView>,
    surface_texture: Option<wgpu::SurfaceTexture>,
    lease: FrameLease,
    size: [u32; 2],
    format: GpuTextureFormat,
    buffer_index: Option<u32>,
    preserved: bool,
    configure_generation: u64,
}

impl Drop for NativeSurfaceFrame {
    fn drop(&mut self) {
        drop(self.view.take());
        drop(self.surface_texture.take());
        if self.lease.active {
            self.lease.active = false;
            self.lease
                .coordinator
                .release_discarded(self.lease.configure_generation, self.lease.buffer_index);
        }
    }
}

impl NativeSurfaceFrame {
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
        &self
            .surface_texture
            .as_ref()
            .expect("surface frame alive")
            .texture
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn wgpu_view(&self) -> &wgpu::TextureView {
        self.view.as_ref().expect("surface frame alive")
    }
}

impl NativeSurface {
    pub(crate) fn create(
        instance: &wgpu::Instance,
        gpu: GpuContext,
        visual: &NativeVisual,
    ) -> Result<Self, String> {
        let surface = unsafe {
            // SAFETY: the visual is alive, and wgpu retains it for the surface.
            #[cfg(target_os = "windows")]
            let target = wgpu::SurfaceTargetUnsafe::CompositionVisual(visual.as_raw());
            #[cfg(target_os = "macos")]
            let target = wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(visual.as_raw());
            instance.create_surface_unsafe(target)
        }
        .map_err(|error| format!("create composition native surface: {error}"))?;
        let capabilities = surface.get_capabilities(__framework::adapter(&gpu));
        if !capabilities.alpha_modes.contains(&ALPHA_MODE) {
            return Err("composition native surface does not support transparency".into());
        }
        Ok(Self {
            coordinator: Arc::new(SurfaceCoordinator::new(
                NativeSurfaceBackend {
                    surface,
                    capabilities,
                    config: None,
                    starved_since: None,
                },
                true,
            )),
            gpu,
        })
    }

    /// Configures or resizes the swapchain on the UI thread, waiting briefly for
    /// any in-flight producer frame to present or drop before reconfiguring.
    ///
    /// Returns [`NativeSurfaceConfigureStatus::Deferred`] without error if the
    /// producer still holds a frame past the wait budget.
    pub fn configure_with_status(
        &self,
        visual: &NativeVisual,
        width: u32,
        height: u32,
        format: GpuTextureFormat,
        present_mode: SurfacePresentMode,
    ) -> Result<NativeSurfaceConfigureStatus, String> {
        if width == 0 || height == 0 {
            return Err("native surface dimensions must be non-zero".into());
        }
        let max_dim = self.gpu.capabilities().max_texture_dimension_2d().max(1);
        let width = width.min(max_dim);
        let height = height.min(max_dim);
        let wgpu_format = __framework::format_to_wgpu(format);
        let state = self
            .coordinator
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !state.backend.capabilities.formats.contains(&wgpu_format) {
            return Err(format!(
                "composition native surface does not support format {wgpu_format:?}"
            ));
        }
        let requested_mode = crate::window_service::surface_present_mode_to_wgpu(present_mode);
        let resolved_mode = if state
            .backend
            .capabilities
            .present_modes
            .contains(&requested_mode)
        {
            requested_mode
        } else {
            wgpu::PresentMode::Fifo
        };
        let matches_existing = |state: &FlightState<NativeSurfaceBackend>| {
            !self.coordinator.needs_reconfigure.load(Ordering::Acquire)
                && state.backend.config.as_ref().is_some_and(|existing| {
                    existing.width == width
                        && existing.height == height
                        && existing.format == wgpu_format
                        && existing.present_mode == resolved_mode
                })
        };
        if matches_existing(&state) {
            return Ok(NativeSurfaceConfigureStatus::Unchanged);
        }
        let (mut state, idle) = self
            .coordinator
            .wait_idle_for_configure(state, RECONFIGURE_WAIT_BUDGET);
        if !idle {
            return Ok(NativeSurfaceConfigureStatus::Deferred);
        }
        if matches_existing(&state) {
            return Ok(NativeSurfaceConfigureStatus::Unchanged);
        }
        let usage = state.backend.capabilities.usages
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
            alpha_mode: ALPHA_MODE,
            view_formats: Vec::new(),
            color_space,
        };
        __framework::with_submission_lock(&self.gpu, || {
            state
                .backend
                .surface
                .configure(__framework::device(&self.gpu), &config);
        });
        state.backend.config = Some(config);
        state.presented_buffers.reset();
        self.coordinator
            .needs_reconfigure
            .store(false, Ordering::Release);
        drop(state);
        #[cfg(target_os = "windows")]
        visual.mark_content_changed();
        // Core Animation shows a layer's drawable without a tree change.
        #[cfg(target_os = "macos")]
        let _ = visual;
        Ok(NativeSurfaceConfigureStatus::Configured)
    }

    /// Configures or resizes the swapchain on the UI thread.
    ///
    /// Returns `Ok(true)` when the swapchain was reconfigured and `visual` was
    /// marked dirty for the host's per-frame composition commit, or `Ok(false)`
    /// when the current configuration already matched or was deferred for an
    /// in-flight frame.
    pub fn configure(
        &self,
        visual: &NativeVisual,
        width: u32,
        height: u32,
        format: GpuTextureFormat,
        present_mode: SurfacePresentMode,
    ) -> Result<bool, String> {
        self.configure_with_status(visual, width, height, format, present_mode)
            .map(|status| matches!(status, NativeSurfaceConfigureStatus::Configured))
    }

    pub fn configured_spec(&self) -> Option<(u32, u32, GpuTextureFormat)> {
        let state = self
            .coordinator
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state
            .backend
            .config
            .as_ref()
            .map(|c| (c.width, c.height, __framework::format_from_wgpu(c.format)))
    }

    pub fn needs_reconfigure(&self) -> bool {
        self.coordinator.needs_reconfigure.load(Ordering::Acquire)
    }

    pub fn device_generation(&self) -> DeviceGeneration {
        self.gpu.generation()
    }

    pub fn supports_format(&self, format: GpuTextureFormat) -> bool {
        let wgpu_format = __framework::format_to_wgpu(format);
        let state = self
            .coordinator
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.backend.capabilities.formats.contains(&wgpu_format)
    }

    /// Acquires the next backbuffer if the swapchain is currently configured
    /// for `(expected_width, expected_height, expected_format)`.
    ///
    /// Returns `Ok(None)` without blocking when the swapchain has not caught
    /// up to a resize/format change yet, and
    /// [`NativeSurfaceError::NoFrameRoom`] without blocking while the
    /// compositor holds every frame the swapchain may queue: a producer with
    /// other consumers must not run at this surface's refresh. macOS cannot
    /// tell and may wait up to about a refresh.
    pub fn acquire_frame(
        &self,
        expected_width: u32,
        expected_height: u32,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<NativeSurfaceFrame>, NativeSurfaceError> {
        self.acquire_frame_inner(Some((expected_width, expected_height)), expected_format)
    }

    /// Acquires the next backbuffer for `expected_format` regardless of the
    /// swapchain's current dimensions, allowing a caller with a scaling blit
    /// pass to present smoothly during live window resize.
    pub fn acquire_current_frame(
        &self,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<NativeSurfaceFrame>, NativeSurfaceError> {
        self.acquire_frame_inner(None, expected_format)
    }

    fn acquire_frame_inner(
        &self,
        expected_size: Option<(u32, u32)>,
        expected_format: GpuTextureFormat,
    ) -> Result<Option<NativeSurfaceFrame>, NativeSurfaceError> {
        let mut state = self
            .coordinator
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(config) = state.backend.config.as_ref() else {
            return Err(NativeSurfaceError::Unconfigured);
        };
        if let Err(err) = self.coordinator.acquire_gate(&state) {
            return match err {
                NativeSurfaceError::Timeout => Ok(None),
                other => Err(other),
            };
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
        let configured_size = [config.width, config.height];
        let room = state.backend.take_frame_room();
        if !may_acquire(room, &mut state.backend.starved_since, Instant::now()) {
            nana_diagnostics::metric!(nana_diagnostics::framework::gpu::NATIVE_PRESENT_SKIPPED);
            return Err(NativeSurfaceError::NoFrameRoom);
        }
        let surface_texture = match state.backend.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => frame,
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.coordinator
                    .needs_reconfigure
                    .store(true, Ordering::Release);
                frame
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.coordinator
                    .needs_reconfigure
                    .store(true, Ordering::Release);
                return Err(NativeSurfaceError::NeedsReconfigure);
            }
            wgpu::CurrentSurfaceTexture::Timeout => return Err(NativeSurfaceError::Timeout),
            wgpu::CurrentSurfaceTexture::Occluded => return Ok(None),
            wgpu::CurrentSurfaceTexture::Validation => {
                self.coordinator
                    .needs_reconfigure
                    .store(true, Ordering::Release);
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
        state.frame_in_flight = true;
        Ok(Some(NativeSurfaceFrame {
            view: Some(view),
            surface_texture: Some(surface_texture),
            lease: FrameLease {
                coordinator: Arc::clone(&self.coordinator) as Arc<dyn FlightRelease>,
                configure_generation,
                buffer_index,
                active: true,
            },
            size: configured_size,
            format: expected_format,
            buffer_index,
            preserved,
            configure_generation,
        }))
    }

    /// Presents `frame` on the shared command queue, on Windows with DXGI
    /// `Present1` dirty rectangles when `frame.preserved()` is true and `damage_rect` is
    /// a valid non-empty rectangle within the surface bounds.
    pub fn present_frame(&self, mut frame: NativeSurfaceFrame, damage_rect: Option<[u32; 4]>) {
        drop(frame.view.take());
        let Some(surface_texture) = frame.surface_texture.take() else {
            return;
        };
        let valid_damage = frame
            .preserved
            .then_some(damage_rect)
            .flatten()
            .and_then(|rect| clamp_damage_rect(rect, frame.size));
        let buffer_index = frame.buffer_index;
        let configure_generation = frame.configure_generation;
        let mut state = self
            .coordinator
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        __framework::present_with_submission_lock(
            &self.gpu,
            __framework::PresentKind::Native,
            || {
                let queue = __framework::queue(&self.gpu);
                if let Some(rect) = valid_damage {
                    queue.present_with_damage(surface_texture, &[rect]);
                } else {
                    queue.present(surface_texture);
                }
            },
        );
        state
            .presented_buffers
            .mark_presented(configure_generation, buffer_index);
        frame
            .lease
            .disarm(&mut state, &self.coordinator.frame_released);
    }

    /// Abandons an acquired frame without presenting it and flags the
    /// swapchain for reconfiguration on the next UI sync if `frame` belongs to
    /// the current configure generation.
    pub fn discard_frame(&self, frame: NativeSurfaceFrame) {
        drop(frame);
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
    use super::{FlightRelease, clamp_damage_rect};

    #[test]
    fn a_surface_without_frame_room_skips_until_the_starved_limit() {
        use super::{STARVED_LIMIT, may_acquire};
        let start = std::time::Instant::now();
        let mut since = None;
        assert!(may_acquire(true, &mut since, start));
        assert!(!may_acquire(false, &mut since, start));
        assert!(!may_acquire(false, &mut since, start + STARVED_LIMIT / 2));
        // Room in between starts the count again.
        assert!(may_acquire(true, &mut since, start + STARVED_LIMIT / 2));
        assert!(!may_acquire(false, &mut since, start + STARVED_LIMIT));
        assert!(may_acquire(false, &mut since, start + STARVED_LIMIT * 2));
    }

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

    struct DummyBackend {
        acquired: bool,
        configure_count: usize,
        present_count: usize,
    }

    struct DummyFrame {
        lease: super::FrameLease,
        coord: std::sync::Arc<super::SurfaceCoordinator<DummyBackend>>,
        buffer_index: Option<u32>,
        generation: u64,
        presented: bool,
    }

    impl Drop for DummyFrame {
        fn drop(&mut self) {
            if !self.presented && self.lease.active {
                {
                    let mut state = self.coord.state.lock().unwrap();
                    assert!(
                        state.backend.acquired,
                        "discard/drop must happen while acquired == true"
                    );
                    state.backend.acquired = false;
                }
                self.lease.active = false;
                self.coord
                    .release_discarded(self.lease.configure_generation, self.lease.buffer_index);
            }
        }
    }

    #[test]
    fn coordinator_prevents_configure_overlap_and_handles_drop_present_discard() {
        use std::sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        };
        use std::time::Duration;

        let coord = Arc::new(super::SurfaceCoordinator::new(
            DummyBackend {
                acquired: false,
                configure_count: 0,
                present_count: 0,
            },
            true,
        ));

        // Initial configure.
        {
            let state = coord.state.lock().unwrap();
            let (mut state, idle) = coord.wait_idle_for_configure(state, Duration::from_millis(50));
            assert!(idle);
            assert!(!state.backend.acquired);
            state.backend.configure_count += 1;
            state.presented_buffers.reset();
            coord.needs_reconfigure.store(false, Ordering::Release);
        }

        let stop = Arc::new(AtomicBool::new(false));
        let prod_coord = Arc::clone(&coord);
        let prod_stop = Arc::clone(&stop);
        let producer = std::thread::spawn(move || {
            let mut iter = 0u32;
            while !prod_stop.load(Ordering::Acquire) && iter < 400 {
                iter += 1;
                let frame = {
                    let mut state = prod_coord.state.lock().unwrap();
                    if prod_coord.acquire_gate(&state).is_err() {
                        drop(state);
                        std::thread::yield_now();
                        continue;
                    }
                    assert!(!state.backend.acquired);
                    state.backend.acquired = true;
                    state.frame_in_flight = true;
                    let generation = state.presented_buffers.configure_generation;
                    let buffer_index = Some(iter % 2);
                    DummyFrame {
                        lease: super::FrameLease {
                            coordinator: Arc::clone(&prod_coord) as Arc<dyn super::FlightRelease>,
                            configure_generation: generation,
                            buffer_index,
                            active: true,
                        },
                        coord: Arc::clone(&prod_coord),
                        buffer_index,
                        generation,
                        presented: false,
                    }
                };

                // Double acquire while in flight must be blocked.
                {
                    let state = prod_coord.state.lock().unwrap();
                    assert_eq!(
                        prod_coord.acquire_gate(&state),
                        Err(super::NativeSurfaceError::Timeout)
                    );
                }

                if iter.is_multiple_of(3) {
                    std::thread::sleep(Duration::from_micros(150));
                }

                if iter.is_multiple_of(7) {
                    // Explicit discard/drop path (never marks presented, flags reconfigure).
                    drop(frame);
                } else {
                    let mut frame = frame;
                    frame.presented = true;
                    let mut state = prod_coord.state.lock().unwrap();
                    assert!(state.backend.acquired);
                    state.backend.acquired = false;
                    state.backend.present_count += 1;
                    state
                        .presented_buffers
                        .mark_presented(frame.generation, frame.buffer_index);
                    frame.lease.disarm(&mut state, &prod_coord.frame_released);
                }
            }
        });

        let ui_coord = Arc::clone(&coord);
        let ui = std::thread::spawn(move || {
            for _ in 0..80 {
                let state = ui_coord.state.lock().unwrap();
                let (mut state, idle) =
                    ui_coord.wait_idle_for_configure(state, Duration::from_millis(50));
                assert!(idle, "producer releases well within 50ms budget");
                assert!(
                    !state.backend.acquired,
                    "configure must NEVER run while a surface output is still acquired"
                );
                state.backend.configure_count += 1;
                state.presented_buffers.reset();
                ui_coord.needs_reconfigure.store(false, Ordering::Release);
                drop(state);
                std::thread::sleep(Duration::from_micros(200));
            }
        });

        ui.join().unwrap();
        stop.store(true, Ordering::Release);
        producer.join().unwrap();

        let state = coord.state.lock().unwrap();
        assert!(!state.frame_in_flight);
        assert_eq!(state.reconfigure_waiters, 0);
        assert!(!state.backend.acquired);
        assert!(state.backend.configure_count >= 80);
    }

    #[test]
    fn coordinator_configure_times_out_to_deferred_when_frame_held_past_budget() {
        use std::sync::{Arc, atomic::Ordering};
        use std::time::Duration;

        let coord = Arc::new(super::SurfaceCoordinator::new((), false));
        let mut frame = {
            let mut state = coord.state.lock().unwrap();
            state.presented_buffers.reset();
            state.frame_in_flight = true;
            super::FrameLease {
                coordinator: Arc::clone(&coord) as Arc<dyn super::FlightRelease>,
                configure_generation: 1,
                buffer_index: Some(0),
                active: true,
            }
        };

        let state = coord.state.lock().unwrap();
        let (mut state, idle) = coord.wait_idle_for_configure(state, Duration::from_millis(5));
        assert!(!idle, "held frame must time out gracefully as deferred");
        assert!(coord.needs_reconfigure.load(Ordering::Acquire));
        assert_eq!(state.reconfigure_waiters, 0);

        frame.disarm(&mut state, &coord.frame_released);
        assert!(!state.frame_in_flight);
    }
}
