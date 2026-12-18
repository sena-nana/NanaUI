//! The hosted device and its window surfaces.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use nana_gpu::{__framework, GpuContext, GpuDeviceLost, GpuTextureFormat};
#[cfg(all(test, target_os = "windows"))]
use nana_ui_renderer::__framework::dx12_shader_compiler;
use nana_ui_renderer::__framework::{
    AdapterCapabilitySummary, adapter_capability_summary, alpha_mode_needs_surface_recreate,
    automatic_adapter_with_capabilities, bootstrap_surface_config_raw,
    bootstrapped_device_from_wgpu, bootstrapped_device_into_parts, clamp_surface_extent,
    gpu_power_to_wgpu, instance_descriptor, live_resize_policy_change, on_preferred_backend,
    paint_options_for_surface_profile_raw, pick_adapter_with_capabilities, preferred_alpha_mode,
    preferred_backend, preferred_live_present_mode, preferred_surface_format_for_adapter,
    profile_color_space, profile_format, record_surface_hdr, request_shared_device,
    resolve_surface_profile_with_format_support, resolve_tone_map_headroom, steady_frame_latency,
    surface_alpha_mode_from_wgpu, surface_present_mode_from_wgpu, surface_size_changed,
};
#[cfg(test)]
use nana_ui_renderer::__framework::{preferred_surface_format, resolve_surface_profile_internal};
use nana_ui_renderer::{
    GpuAdapterChoice, GpuAdapterInfo, GpuAdapterSelection, GpuBackendPolicy, GpuDeviceType,
    GpuPowerPreference, ResolvedSurfaceProfile, ScenePresentationParameters,
    ScenePresentationProfile, SurfaceAlphaMode, SurfaceBootstrapError, SurfaceBootstrapOptions,
    SurfacePresentMode, SurfacePresentationPolicy, WindowSurfaceInfo, surface_profile_changed,
};

fn adapter_info_from_wgpu(info: &wgpu::AdapterInfo) -> GpuAdapterInfo {
    GpuAdapterInfo {
        name: info.name.clone(),
        vendor: info.vendor,
        device: info.device,
        device_type: match info.device_type {
            wgpu::DeviceType::Other => GpuDeviceType::Other,
            wgpu::DeviceType::IntegratedGpu => GpuDeviceType::IntegratedGpu,
            wgpu::DeviceType::DiscreteGpu => GpuDeviceType::DiscreteGpu,
            wgpu::DeviceType::VirtualGpu => GpuDeviceType::VirtualGpu,
            wgpu::DeviceType::Cpu => GpuDeviceType::Cpu,
        },
        pci_bus_id: info.device_pci_bus_id.clone(),
    }
}

fn surface_bootstrap_options(
    target_mode: HostedSurfaceMode,
    policy: SurfacePresentationPolicy,
    want_transparent: bool,
) -> SurfaceBootstrapOptions {
    SurfaceBootstrapOptions {
        transparent: want_transparent,
        presentation_policy: policy,
        require_premultiplied_alpha: match target_mode {
            HostedSurfaceMode::Window => false,
            #[cfg(target_os = "windows")]
            HostedSurfaceMode::WindowsComposition => true,
        },
        ..SurfaceBootstrapOptions::default()
    }
}

pub(crate) fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    use std::thread::Thread;

    unsafe fn clone_waker(ptr: *const ()) -> RawWaker {
        let arc = unsafe { std::mem::ManuallyDrop::new(Arc::from_raw(ptr as *const Thread)) };
        let cloned = Arc::clone(&arc);
        RawWaker::new(Arc::into_raw(cloned) as *const (), &VTABLE)
    }
    unsafe fn wake(ptr: *const ()) {
        let arc = unsafe { Arc::from_raw(ptr as *const Thread) };
        arc.unpark();
    }
    unsafe fn wake_by_ref(ptr: *const ()) {
        let arc = unsafe { std::mem::ManuallyDrop::new(Arc::from_raw(ptr as *const Thread)) };
        arc.unpark();
    }
    unsafe fn drop_waker(ptr: *const ()) {
        unsafe { drop(Arc::from_raw(ptr as *const Thread)) };
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(clone_waker, wake, wake_by_ref, drop_waker);

    let thread = Arc::new(std::thread::current());
    let waker =
        unsafe { Waker::from_raw(RawWaker::new(Arc::into_raw(thread) as *const (), &VTABLE)) };
    let mut cx = Context::from_waker(&waker);
    let mut pinned = std::pin::pin!(future);
    loop {
        match pinned.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => std::thread::park(),
        }
    }
}

/// Native presentation mechanism, selected before creating the window surface.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HostedSurfaceMode {
    #[default]
    Window,
    #[cfg(target_os = "windows")]
    WindowsComposition,
}

#[derive(Clone)]
enum HostedSurfaceTarget {
    Window,
    #[cfg(target_os = "windows")]
    WindowsComposition(nana_window::composition::WindowsComposition),
}

impl HostedSurfaceTarget {
    fn new(
        mode: HostedSurfaceMode,
        _window: Arc<dyn winit::window::Window>,
    ) -> Result<Self, HostedGpuError> {
        match mode {
            HostedSurfaceMode::Window => Ok(Self::Window),
            #[cfg(target_os = "windows")]
            HostedSurfaceMode::WindowsComposition => {
                nana_window::composition::WindowsComposition::new(_window)
                    .map(Self::WindowsComposition)
                    .map_err(|e| HostedGpuError::SurfaceCreation(e.to_string()))
            }
        }
    }

    fn mode(&self) -> HostedSurfaceMode {
        match self {
            Self::Window => HostedSurfaceMode::Window,
            #[cfg(target_os = "windows")]
            Self::WindowsComposition(_) => HostedSurfaceMode::WindowsComposition,
        }
    }

    fn create_surface(
        &self,
        instance: &wgpu::Instance,
        window: Arc<dyn winit::window::Window>,
    ) -> Result<wgpu::Surface<'static>, HostedGpuError> {
        let result = match self {
            Self::Window => instance.create_surface(window),
            #[cfg(target_os = "windows")]
            Self::WindowsComposition(composition) => {
                // The tree retains the COM visual and HWND; WGPU adds its own visual reference.
                unsafe {
                    instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CompositionVisual(
                        composition.ui_visual(),
                    ))
                }
            }
        };
        result.map_err(|e| HostedGpuError::SurfaceCreation(e.to_string()))
    }

    fn commit(&self) -> Result<(), HostedGpuError> {
        match self {
            Self::Window => Ok(()),
            #[cfg(target_os = "windows")]
            // The swapchain WGPU just bound to the UI visual is staged on the
            // composition device, not on the tree, so this commit is not
            // optional the way a frame's is.
            Self::WindowsComposition(composition) => composition
                .commit_external()
                .map_err(|e| HostedGpuError::SurfaceCreation(e.to_string())),
        }
    }
}

/// Whether a window in this process may be created for a platform compositor.
///
/// The question has to be answered before any window exists —
/// `WS_EX_NOREDIRECTIONBITMAP` is a creation-time flag winit owns and nothing
/// can set durably afterwards. Proving the answer means creating a DX12
/// instance and enumerating its adapters, which creates a device on every
/// adapter: hundreds of milliseconds that would block the event thread before
/// the first window. So the answer is optimistic. The device request makes
/// the same enumeration off the event thread, and a composed target it cannot
/// build falls back to the plain path like any other composed failure.
pub(crate) struct GpuBootstrap {
    /// Whether a window in this process can present through a platform
    /// compositor. It answers only that: what a client's alpha then turns out
    /// to be is the surface's answer once it negotiates, and the plain path is
    /// not automatically opaque — a Vulkan surface negotiates `PreMultiplied`
    /// on it.
    composition: bool,
}

impl GpuBootstrap {
    /// A bootstrap that was not asked about composition.
    pub(crate) const fn plain() -> Self {
        Self { composition: false }
    }

    /// Answers composition capability without touching the GPU.
    ///
    /// `host_backend` is the backend of a GPU context an embedder already
    /// built: composition is only on the table when that context is DX12.
    /// Otherwise it is on the table wherever `WGPU_BACKEND` leaves DX12 to
    /// select; the device request proves it.
    pub(crate) fn probe(host_backend: Option<wgpu::Backend>) -> Self {
        #[cfg(target_os = "windows")]
        {
            let composition = match host_backend {
                Some(backend) => backend == wgpu::Backend::Dx12,
                None => wgpu::Backends::from_env()
                    .unwrap_or_default()
                    .contains(wgpu::Backends::DX12),
            };
            Self { composition }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = host_backend;
            Self::plain()
        }
    }

    pub(crate) const fn composition_available(&self) -> bool {
        self.composition
    }
}

fn surface_alpha(
    mode: HostedSurfaceMode,
    modes: &[wgpu::CompositeAlphaMode],
    transparent: bool,
) -> Result<wgpu::CompositeAlphaMode, HostedGpuError> {
    match mode {
        HostedSurfaceMode::Window => Ok(preferred_alpha_mode(modes, transparent)),
        #[cfg(target_os = "windows")]
        HostedSurfaceMode::WindowsComposition => {
            if modes.contains(&wgpu::CompositeAlphaMode::PreMultiplied) {
                Ok(wgpu::CompositeAlphaMode::PreMultiplied)
            } else {
                Err(HostedGpuError::SurfaceCreation(
                    "DirectComposition requires premultiplied alpha".into(),
                ))
            }
        }
    }
}

/// One window and surface attached to a shared hosted GPU context.
pub struct HostedGpuSurface {
    surface: wgpu::Surface<'static>,
    target: HostedSurfaceTarget,
    window: Arc<dyn winit::window::Window>,
    needs_target_commit: bool,
    needs_recovery: bool,
    /// A suboptimal frame is still presented; the surface cannot be configured
    /// while that frame is alive, so reconfiguration waits for the next acquire.
    needs_reconfigure: bool,
    format: wgpu::TextureFormat,
    profile: ResolvedSurfaceProfile,
    /// Most recent advisory HDR/luminance metadata for this surface's display.
    ///
    /// Surface capabilities decide whether an HDR profile may be configured;
    /// this value only tunes the presentation transform.  It is refreshed on
    /// window/display events, rather than queried on every frame.
    hdr_info: wgpu::DisplayHdrInfo,
    configuration: wgpu::SurfaceConfiguration,
    want_transparent: bool,
    /// Whether this surface spent its one alpha-mode rebuild. Never cleared:
    /// `rebind` reads the alpha mode off the incoming surface instead.
    alpha_recreate_attempted: bool,
    /// Live-resize present mode resolved from this surface's capabilities.
    /// Present-mode support is fixed per surface and adapter, so it is
    /// resolved at surface creation instead of re-queried every live frame.
    live_present_mode: wgpu::PresentMode,
    /// The window's program keeps presenting continuously (`FrameDemand::Continuous`
    /// or `RuntimeProgram::continuous_presentation`).
    /// On DX12 such a surface runs at DXGI maximum frame latency 2; see
    /// [`steady_frame_latency`].
    continuous_redraw: bool,
    /// Monotonic counter bumped whenever the underlying swapchain is
    /// configured or recreated, so what each backbuffer was known to hold can
    /// be forgotten.
    configure_generation: u64,
}

impl HostedGpuSurface {
    #[cfg(target_os = "windows")]
    pub fn windows_composition(&self) -> Option<&nana_window::composition::WindowsComposition> {
        match &self.target {
            HostedSurfaceTarget::WindowsComposition(composition) => Some(composition),
            HostedSurfaceTarget::Window => None,
        }
    }

    fn commit_target(&mut self) -> Result<(), HostedGpuError> {
        if self.needs_target_commit {
            self.target.commit()?;
            self.needs_target_commit = false;
        }
        Ok(())
    }

    pub(crate) fn window(&self) -> &Arc<dyn winit::window::Window> {
        &self.window
    }

    pub const fn format(&self) -> GpuTextureFormat {
        __framework::format_from_wgpu(self.format)
    }

    /// The concrete colour profile negotiated for this surface.
    pub const fn profile(&self) -> ResolvedSurfaceProfile {
        self.profile
    }

    pub(crate) fn present_mode(&self) -> SurfacePresentMode {
        surface_present_mode_from_wgpu(self.configuration.present_mode)
    }

    pub(crate) fn surface_info(
        &self,
        generation: nana_gpu::DeviceGeneration,
        display: Option<nana_ui_platform::DisplayInfo>,
    ) -> Option<WindowSurfaceInfo> {
        if self.needs_recovery || self.needs_reconfigure || self.needs_target_commit {
            return None;
        }
        let config = &self.configuration;
        Some(WindowSurfaceInfo {
            extent: [config.width, config.height],
            format: __framework::format_from_wgpu(config.format),
            color_space: self.profile.scene_profile().color_space,
            present_mode: surface_present_mode_from_wgpu(config.present_mode),
            alpha_mode: surface_alpha_mode_from_wgpu(config.alpha_mode),
            desired_maximum_frame_latency: config.desired_maximum_frame_latency,
            device_generation: generation,
            display,
        })
    }

    /// Return the latest advisory display HDR metadata for an interop host.
    /// The returned value is a snapshot; call this after a display/window
    /// event rather than polling it on every frame.
    #[cfg(feature = "wgpu-interop")]
    pub fn display_hdr_info(&self) -> wgpu::DisplayHdrInfo {
        self.hdr_info.clone()
    }

    /// Cached multiplier above SDR reference white that the display can drive.
    /// Active HDR surfaces without live platform metadata fall back to the
    /// conservative default HDR budget (`16.0`), while SDR surfaces use `1.0`.
    /// This is advisory and must never be used as the sole HDR capability test.
    pub(crate) fn tone_map_headroom(&self) -> f32 {
        resolve_tone_map_headroom(self.profile, &self.hdr_info)
    }

    /// Cached SDR reference white in nits.  wgpu only reports it on platforms
    /// with absolute luminance metadata; the 80-nit fallback matches the
    /// scRGB convention used by the presentation pipeline and wgpu's HDR
    /// reference example.
    pub(crate) fn reference_white_nits(&self) -> f32 {
        self.hdr_info
            .luminance
            .and_then(|luminance| luminance.sdr_white_nits)
            .filter(|value| value.is_finite() && *value > 0.0)
            .unwrap_or(80.0)
    }

    /// Snapshot the event-cached presentation parameters for the Scene
    /// painter. Unknown metadata uses the conservative, finite defaults; the
    /// surface profile itself remains the capability authority.
    pub(crate) fn presentation_parameters(&self) -> ScenePresentationParameters {
        paint_options_for_surface_profile_raw(&self.configuration, self.profile, &self.hdr_info)
            .presentation
    }

    /// Re-query advisory display metadata after a display/configuration event.
    /// Returns `true` only when the cached value changed, allowing the host to
    /// request one redraw without rebuilding application state or pipelines.
    pub(crate) fn refresh_hdr_info(&mut self, gpu: &GpuContext) -> bool {
        let next = self.surface.display_hdr_info(__framework::adapter(gpu));
        if next == self.hdr_info {
            return false;
        }
        self.hdr_info = next;
        record_surface_hdr(self.profile, &self.hdr_info);
        true
    }

    /// Re-query surface colour capabilities and advisory display metadata after
    /// an embedder's display/HDR notification. Returns `true` when either the
    /// resolved surface profile or presentation parameters changed.
    #[cfg(feature = "wgpu-interop")]
    pub fn refresh_display_hdr_info(&mut self, graphics: &HostedGpuShared) -> bool {
        let profile_changed = self.re_resolve_profile(&graphics.gpu);
        let hdr_changed = self.refresh_hdr_info(&graphics.gpu);
        profile_changed || hdr_changed
    }

    /// Resolve the profile again against what the surface offers now (on
    /// another display, or after the alpha mode changed) and reconfigure
    /// when it moved. Whether it did.
    pub(crate) fn re_resolve_profile(&mut self, gpu: &GpuContext) -> bool {
        let capabilities = self.surface.get_capabilities(__framework::adapter(gpu));
        let Some(next) = resolve_surface_profile_with_format_support(
            self.profile.requested,
            &capabilities,
            self.want_transparent,
            |format| gpu.supports_render_format(__framework::format_from_wgpu(format)),
        ) else {
            return false;
        };
        if next.fallback.is_some() {
            nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
        }
        if !surface_profile_changed(self.profile, next) {
            return false;
        }
        self.profile = next;
        self.format = profile_format(next);
        self.configuration.format = profile_format(next);
        self.configuration.color_space = profile_color_space(next);
        record_surface_hdr(self.profile, &self.hdr_info);
        self.reconfigure(gpu);
        true
    }

    /// Alpha composition mode selected from the native surface capabilities.
    pub const fn alpha_mode(&self) -> SurfaceAlphaMode {
        surface_alpha_mode_from_wgpu(self.configuration.alpha_mode)
    }

    pub(crate) const fn wgpu_alpha_mode(&self) -> wgpu::CompositeAlphaMode {
        self.configuration.alpha_mode
    }

    pub fn physical_size(&self) -> (u32, u32) {
        let size = self.window.surface_size();
        (size.width, size.height)
    }

    pub fn is_drawable(&self) -> bool {
        let size = self.window.surface_size();
        size.width > 0 && size.height > 0
    }

    /// Resize and reconfigure this surface from the current native window size.
    ///
    /// This is the low-level surface operation. Embedding hosts should normally
    /// call [`HostedGpuShared::resize_surface`] so the surface is always paired
    /// with the device that owns it. The method remains public for advanced
    /// hosts that retain the surface and device as separate parts via
    /// [`HostedGpuContext::into_parts`].
    #[doc(hidden)]
    pub fn resize(&mut self, gpu: &GpuContext) {
        let raw = self.window.surface_size();
        let max_dim = gpu.capabilities().max_texture_dimension_2d();
        let clamped = clamp_surface_extent((raw.width, raw.height), max_dim);
        if !surface_size_changed(
            (self.configuration.width, self.configuration.height),
            clamped,
        ) {
            return;
        }
        self.configuration.width = clamped.0;
        self.configuration.height = clamped.1;
        self.reconfigure(gpu);
    }

    /// Apply size and live-resize present policy, then configure at most once.
    ///
    /// This is the low-level surface operation. Embedding hosts should normally
    /// call [`HostedGpuShared::prepare_surface_frame`] so the surface is always
    /// paired with the device that owns it. The method remains public for
    /// advanced hosts that retain the surface and device as separate parts via
    /// [`HostedGpuContext::into_parts`].
    #[doc(hidden)]
    pub fn prepare_frame(&mut self, gpu: &GpuContext, live: bool) {
        let raw = self.window.surface_size();
        let max_dim = gpu.capabilities().max_texture_dimension_2d();
        let clamped = clamp_surface_extent((raw.width, raw.height), max_dim);
        let latency =
            steady_frame_latency(live, self.continuous_redraw, gpu.capabilities().backend());
        let mut changed = self.apply_live_resize_policy(latency);
        if surface_size_changed(
            (self.configuration.width, self.configuration.height),
            clamped,
        ) {
            self.configuration.width = clamped.0;
            self.configuration.height = clamped.1;
            changed = true;
        }
        if changed {
            self.reconfigure(gpu);
        }
    }

    /// Whether the window's program keeps redrawing. Takes effect at the next
    /// [`Self::prepare_frame`]; a change reconfigures the swapchain once.
    pub(crate) fn set_continuous_redraw(&mut self, continuous: bool) {
        self.continuous_redraw = continuous;
    }

    fn apply_live_resize_policy(&mut self, frame_latency: u32) -> bool {
        let Some((present_mode, desired_maximum_frame_latency)) = live_resize_policy_change(
            self.configuration.present_mode,
            self.configuration.desired_maximum_frame_latency,
            self.live_present_mode,
            frame_latency,
        ) else {
            return false;
        };
        self.configuration.present_mode = present_mode;
        self.configuration.desired_maximum_frame_latency = desired_maximum_frame_latency;
        self.configuration.width > 0 && self.configuration.height > 0
    }

    pub(crate) const fn configure_generation(&self) -> u64 {
        self.configure_generation
    }

    fn reconfigure(&mut self, gpu: &GpuContext) {
        __framework::with_submission_lock(gpu, || {
            self.surface
                .configure(__framework::device(gpu), &self.configuration);
        });
        self.configure_generation = self.configure_generation.wrapping_add(1);
        self.needs_reconfigure = false;
    }

    fn apply_alpha_mode(
        &mut self,
        instance: &wgpu::Instance,
        gpu: &GpuContext,
        want_transparent: bool,
    ) -> Result<(), HostedGpuError> {
        let capabilities = self.surface.get_capabilities(__framework::adapter(gpu));
        if self.target.mode() == HostedSurfaceMode::Window
            && alpha_mode_needs_surface_recreate(
                want_transparent,
                &capabilities.alpha_modes,
                self.alpha_recreate_attempted,
            )
        {
            self.alpha_recreate_attempted = true;
            return self.recover_with_alpha(instance, gpu, want_transparent);
        }
        let alpha_mode = surface_alpha(
            self.target.mode(),
            &capabilities.alpha_modes,
            want_transparent,
        )?;
        let transparency_changed = self.want_transparent != want_transparent;
        self.want_transparent = want_transparent;
        if self.configuration.alpha_mode != alpha_mode {
            self.configuration.alpha_mode = alpha_mode;
            self.reconfigure(gpu);
        }
        // A transparent surface wants a format with alpha bits: a 10-bit PQ
        // swapchain keeps only two.
        if transparency_changed {
            self.re_resolve_profile(gpu);
        }
        Ok(())
    }

    /// Move this surface onto another device, in place.
    ///
    /// DXGI allows one swap chain per HWND and wgpu creates it at `configure`,
    /// so the old surface is dropped before the new one is configured; the
    /// other order fails with `Invalid surface`. Every fallible step runs
    /// before the swap, so an error leaves this surface untouched. The target
    /// commit is left to the next `acquire_frame`.
    fn rebind(
        &mut self,
        surface: wgpu::Surface<'static>,
        gpu: &GpuContext,
    ) -> Result<(), HostedGpuError> {
        let raw = self.window.surface_size();
        // Keep the caller's wide-gamut/HDR request across a device migration.
        let options = surface_bootstrap_options(
            self.target.mode(),
            self.profile.requested,
            self.want_transparent,
        );
        let (configuration, profile, hdr_info, live_present_mode) =
            bootstrap_surface_config_raw(&surface, gpu, (raw.width, raw.height), &options)?;
        self.surface = surface;
        self.format = profile_format(profile);
        self.profile = profile;
        self.hdr_info = hdr_info;
        record_surface_hdr(self.profile, &self.hdr_info);
        self.live_present_mode = live_present_mode;
        self.configuration = configuration;
        self.needs_recovery = false;
        self.needs_target_commit = true;
        // `alpha_recreate_attempted` survives: the alpha mode above already
        // comes from the incoming surface, and re-granting it would re-arm the
        // rebuild on every `retry_surfaces` pass.
        self.reconfigure(gpu);
        Ok(())
    }

    fn recover(
        &mut self,
        instance: &wgpu::Instance,
        gpu: &GpuContext,
    ) -> Result<(), HostedGpuError> {
        self.recover_with_alpha(instance, gpu, self.want_transparent)
    }

    fn recover_with_alpha(
        &mut self,
        instance: &wgpu::Instance,
        gpu: &GpuContext,
        want_transparent: bool,
    ) -> Result<(), HostedGpuError> {
        let surface = self.target.create_surface(instance, self.window.clone())?;
        let raw = self.window.surface_size();
        let options =
            surface_bootstrap_options(self.target.mode(), self.profile.requested, want_transparent);
        let (configuration, profile, hdr_info, live_present_mode) =
            bootstrap_surface_config_raw(&surface, gpu, (raw.width, raw.height), &options)?;
        self.live_present_mode = live_present_mode;
        self.format = profile_format(profile);
        self.profile = profile;
        self.hdr_info = hdr_info;
        record_surface_hdr(self.profile, &self.hdr_info);
        self.configuration = configuration;
        self.surface = surface;
        self.needs_target_commit = true;
        self.reconfigure(gpu);
        self.commit_target()?;
        self.want_transparent = want_transparent;
        self.needs_recovery = false;
        Ok(())
    }

    fn acquire_frame(
        &mut self,
        instance: &wgpu::Instance,
        gpu: &GpuContext,
    ) -> Result<SurfaceFrame, HostedGpuError> {
        if !self.is_drawable() {
            return Ok(SurfaceFrame::Skipped);
        }
        if self.needs_recovery {
            self.recover(instance, gpu)?;
        }
        if self.needs_reconfigure {
            self.reconfigure(gpu);
        }
        self.commit_target()?;
        let result = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => Ok(SurfaceFrame::Ready(frame)),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                self.needs_reconfigure = true;
                Ok(SurfaceFrame::Ready(frame))
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                nana_diagnostics::metric!(nana_diagnostics::framework::gpu::SURFACE_OUTDATED);
                // A stale swapchain is the common resize race. Reconfigure and
                // retry once in the same frame so a resize step does not drop
                // its redraw to the next event-loop iteration.
                self.needs_target_commit = true;
                self.reconfigure(gpu);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(frame) => Ok(SurfaceFrame::Ready(frame)),
                    wgpu::CurrentSurfaceTexture::Suboptimal(frame) => {
                        self.needs_reconfigure = true;
                        Ok(SurfaceFrame::Ready(frame))
                    }
                    wgpu::CurrentSurfaceTexture::Validation => {
                        Err(HostedGpuError::SurfaceValidation)
                    }
                    _ => Ok(SurfaceFrame::Retry),
                }
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                nana_diagnostics::metric!(nana_diagnostics::framework::gpu::SURFACE_LOST);
                nana_diagnostics::event!(nana_diagnostics::framework::gpu::SURFACE_LOST_EVENT);
                self.recover(instance, gpu)?;
                Ok(SurfaceFrame::Retry)
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                nana_diagnostics::metric!(nana_diagnostics::framework::gpu::SURFACE_TIMEOUT);
                Ok(SurfaceFrame::Skipped)
            }
            wgpu::CurrentSurfaceTexture::Occluded => Ok(SurfaceFrame::Skipped),
            wgpu::CurrentSurfaceTexture::Validation => Err(HostedGpuError::SurfaceValidation),
        };
        self.commit_target()?;
        result
    }
}

/// GPU bootstrap for advanced native hosts. `into_parts` separates the first
/// surface from the shared device; the Scene host manages every surface equally.
pub struct HostedGpuContext {
    shared: HostedGpuShared,
    primary: HostedGpuSurface,
}

/// The hosted device without ownership of any native window.
#[derive(Clone)]
pub struct HostedGpuShared {
    instance: wgpu::Instance,
    gpu: GpuContext,
    /// The host has started recovering from this device's loss.
    loss_handled: Arc<AtomicBool>,
    /// This device's loss was reported to diagnostics.
    loss_reported: Arc<AtomicBool>,
    /// The adapter the program asked for, asked for again by a replacement
    /// device.
    choice: GpuAdapterChoice,
    /// Power preference for automatic adapter selection, reused on recovery.
    power_preference: GpuPowerPreference,
    /// The process's backend policy, which a replacement device follows too.
    backend_policy: GpuBackendPolicy,
    /// What was found and chosen when this device was created.
    selection: Arc<GpuAdapterSelection>,
}

impl std::ops::Deref for HostedGpuContext {
    type Target = HostedGpuShared;
    fn deref(&self) -> &Self::Target {
        &self.shared
    }
}

impl HostedGpuContext {
    pub fn into_parts(self) -> (HostedGpuShared, HostedGpuSurface) {
        (self.shared, self.primary)
    }

    #[cfg(feature = "wgpu-interop")]
    pub async fn new(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        want_transparent: bool,
    ) -> Result<Self, HostedGpuError> {
        Self::new_with_surface_mode(
            window,
            required_features,
            want_transparent,
            HostedSurfaceMode::Window,
        )
        .await
    }

    #[cfg(feature = "wgpu-interop")]
    pub async fn new_with_surface_mode(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        want_transparent: bool,
        mode: HostedSurfaceMode,
    ) -> Result<Self, HostedGpuError> {
        Self::new_with_surface_mode_policy(
            window,
            required_features,
            want_transparent,
            mode,
            SurfacePresentationPolicy::Auto,
        )
        .await
    }

    /// Create a hosted context whose primary surface requests an explicit
    /// presentation policy. PQ/HLG are selected only when the surface
    /// advertises the exact format/colour-space pair; otherwise resolution
    /// falls back deterministically to the extended-linear or SDR profile.
    #[cfg(feature = "wgpu-interop")]
    pub async fn new_with_surface_policy(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        want_transparent: bool,
        policy: SurfacePresentationPolicy,
    ) -> Result<Self, HostedGpuError> {
        Self::new_with_surface_mode_policy(
            window,
            required_features,
            want_transparent,
            HostedSurfaceMode::Window,
            policy,
        )
        .await
    }

    /// Variant of [`Self::new_with_surface_mode`] that also controls the
    /// colour-presentation policy of the primary surface.
    #[cfg(feature = "wgpu-interop")]
    pub async fn new_with_surface_mode_policy(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        want_transparent: bool,
        mode: HostedSurfaceMode,
        policy: SurfacePresentationPolicy,
    ) -> Result<Self, HostedGpuError> {
        let (pending, request) = PendingPrimarySurface::begin_with_policy(
            window,
            required_features,
            want_transparent,
            mode,
            policy,
            GpuAdapterChoice::Automatic,
            GpuPowerPreference::default(),
            GpuBackendPolicy::Plain,
        )?;
        pending.finish(request.acquire().await?)
    }

    /// Rebuild GPU resources while retaining the primary native visual tree.
    /// Move this context onto a new device, rebinding the primary surface in
    /// place (see [`HostedGpuSurface::rebind`]). Other surfaces follow with
    /// [`HostedGpuShared::recreate_surface`]. An error leaves the context
    /// unchanged.
    #[cfg(feature = "wgpu-interop")]
    pub async fn recreate(
        &mut self,
        required_features: wgpu::Features,
    ) -> Result<(), HostedGpuError> {
        let AcquiredDevice {
            shared, surface, ..
        } = DeviceRequest::new(
            self.primary.window.clone(),
            required_features,
            &self.primary.target,
            self.shared.choice.clone(),
            self.shared.power_preference,
            self.shared.backend_policy,
        )?
        .acquire()
        .await?;
        self.primary.rebind(surface, &shared.gpu)?;
        self.shared = shared;
        Ok(())
    }

    #[cfg(target_os = "windows")]
    pub fn windows_composition(&self) -> Option<&nana_window::composition::WindowsComposition> {
        self.primary.windows_composition()
    }

    pub const fn format(&self) -> GpuTextureFormat {
        self.primary.format()
    }

    /// Alpha composition mode used by the primary native surface.
    pub const fn alpha_mode(&self) -> SurfaceAlphaMode {
        self.primary.alpha_mode()
    }

    pub fn physical_size(&self) -> (u32, u32) {
        self.primary.physical_size()
    }

    pub fn resize(&mut self) {
        self.primary.resize(&self.shared.gpu);
    }

    pub fn prepare_frame(&mut self, live: bool) {
        self.primary.prepare_frame(&self.shared.gpu, live);
    }

    pub fn reconfigure(&mut self) {
        self.primary.reconfigure(&self.shared.gpu);
    }

    pub fn recover_surface(&mut self) -> Result<(), HostedGpuError> {
        self.primary
            .recover(&self.shared.instance, &self.shared.gpu)
    }

    pub fn apply_alpha_mode(&mut self, want_transparent: bool) -> Result<(), HostedGpuError> {
        self.primary
            .apply_alpha_mode(&self.shared.instance, &self.shared.gpu, want_transparent)
    }

    /// Refresh the primary surface's negotiated profile and cached display HDR
    /// metadata after an embedder receives a display/system-HDR notification.
    #[cfg(feature = "wgpu-interop")]
    pub fn refresh_display_hdr_info(&mut self) -> bool {
        let profile_changed = self.primary.re_resolve_profile(&self.shared.gpu);
        let hdr_changed = self.primary.refresh_hdr_info(&self.shared.gpu);
        profile_changed || hdr_changed
    }

    pub fn is_drawable(&self) -> bool {
        self.primary.is_drawable()
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn acquire_frame(&mut self) -> Result<HostedSurfaceFrame, HostedGpuError> {
        self.primary
            .acquire_frame(&self.shared.instance, &self.shared.gpu)
            .map(Into::into)
    }

    /// Abandon an acquired primary frame after encoding fails. Drop all views
    /// and unfinished encoders referencing it before calling this method.
    /// The next acquisition recreates only this surface: on DX12, dropping a
    /// frame does not restore the consumed frame-latency waitable signal.
    #[cfg(feature = "wgpu-interop")]
    pub fn discard_frame(&mut self, frame: wgpu::SurfaceTexture) {
        drop(frame);
        self.primary.needs_recovery = true;
    }
}

impl HostedGpuShared {
    /// Adopt an existing host device (see `GpuContext::from_wgpu`) and the
    /// instance its surfaces are created on, without requesting another
    /// adapter or device. Device-loss notification and replacement remain the
    /// embedding host's responsibility.
    #[cfg(feature = "wgpu-interop")]
    pub fn from_device(instance: wgpu::Instance, gpu: GpuContext) -> Self {
        Self::adopt(instance, gpu)
    }

    fn adopt(instance: wgpu::Instance, gpu: GpuContext) -> Self {
        // An adopted device was not chosen here: the selection only names it.
        let selection = GpuAdapterSelection {
            adapters: vec![adapter_info_from_wgpu(__framework::adapter_info(&gpu))],
            active: Some(0),
            requested_missing: false,
        };
        Self {
            instance,
            gpu,
            loss_handled: Arc::new(AtomicBool::new(false)),
            loss_reported: Arc::new(AtomicBool::new(false)),
            choice: GpuAdapterChoice::Automatic,
            power_preference: GpuPowerPreference::default(),
            backend_policy: GpuBackendPolicy::Plain,
            selection: Arc::new(selection),
        }
    }

    /// A replacement device seeded by `surface`, which is rebound onto it,
    /// on the adapter `choice` asks for.
    pub(crate) async fn rebuild_for_surface(
        surface: &mut HostedGpuSurface,
        choice: GpuAdapterChoice,
        power_preference: GpuPowerPreference,
        backend_policy: GpuBackendPolicy,
    ) -> Result<Self, HostedGpuError> {
        let AcquiredDevice {
            shared,
            surface: raw,
            ..
        } = DeviceRequest::new(
            surface.window.clone(),
            wgpu::Features::empty(),
            &surface.target,
            choice,
            power_preference,
            backend_policy,
        )?
        .acquire()
        .await?;
        surface.rebind(raw, &shared.gpu)?;
        Ok(shared)
    }

    /// The device every surface of this host renders with.
    pub fn gpu(&self) -> &GpuContext {
        &self.gpu
    }
    #[cfg(target_os = "windows")]
    pub(crate) fn wgpu_instance(&self) -> &wgpu::Instance {
        &self.instance
    }
    /// The adapters that could present the window when this device was
    /// created, and which one it runs on.
    pub fn adapter_selection(&self) -> Arc<GpuAdapterSelection> {
        Arc::clone(&self.selection)
    }
    pub(crate) fn adapter_choice(&self) -> &GpuAdapterChoice {
        &self.choice
    }
    pub(crate) fn power_preference(&self) -> GpuPowerPreference {
        self.power_preference
    }
    pub(crate) fn adapter_info(&self) -> &wgpu::AdapterInfo {
        __framework::adapter_info(&self.gpu)
    }
    /// Synchronize a secondary surface with its native size and presentation
    /// policy for the next frame.
    ///
    /// Use this method for surfaces created with [`Self::create_surface`],
    /// [`Self::create_surface_with_policy`], or
    /// [`Self::create_surface_with_mode`]. It keeps the GPU owner and surface
    /// together and is the preferred alternative to calling the hidden
    /// [`HostedGpuSurface::prepare_frame`] operation directly.
    pub fn prepare_surface_frame(&self, surface: &mut HostedGpuSurface, live: bool) {
        surface.prepare_frame(&self.gpu, live);
    }
    pub fn apply_surface_alpha_mode(
        &self,
        surface: &mut HostedGpuSurface,
        want_transparent: bool,
    ) -> Result<(), HostedGpuError> {
        surface.apply_alpha_mode(&self.instance, &self.gpu, want_transparent)
    }
    /// `true` once per lost device: the first call after the loss, so the host
    /// starts recovery once. Loss itself is [`GpuContext::is_lost`].
    pub fn take_device_lost(&self) -> bool {
        self.gpu.is_lost() && !self.loss_handled.swap(true, Ordering::AcqRel)
    }
    /// Loss handling found nothing to recover with (no window to seed the
    /// replacement device); the next check starts it again.
    pub(crate) fn rearm_device_loss(&self) {
        self.loss_handled.store(false, Ordering::Release);
    }
    pub(crate) fn is_device_lost(&self) -> bool {
        self.gpu.is_lost()
    }
    /// The loss report, once per lost device. Also counts as handling the loss.
    pub fn take_device_lost_report(&self) -> Option<GpuDeviceLost> {
        if !self.gpu.is_lost() {
            return None;
        }
        self.loss_handled.store(true, Ordering::Release);
        if self.loss_reported.swap(true, Ordering::AcqRel) {
            return None;
        }
        self.gpu.lost_report()
    }
    pub fn create_surface(
        &self,
        window: Arc<dyn winit::window::Window>,
        want_transparent: bool,
    ) -> Result<HostedGpuSurface, HostedGpuError> {
        self.create_surface_with_policy(window, want_transparent, SurfacePresentationPolicy::Auto)
    }
    pub fn create_surface_with_policy(
        &self,
        window: Arc<dyn winit::window::Window>,
        want_transparent: bool,
        policy: SurfacePresentationPolicy,
    ) -> Result<HostedGpuSurface, HostedGpuError> {
        let target = HostedSurfaceTarget::new(HostedSurfaceMode::Window, window.clone())?;
        self.create_surface_with_target_policy(window, want_transparent, target, policy)
    }
    pub fn create_surface_with_mode(
        &self,
        window: Arc<dyn winit::window::Window>,
        want_transparent: bool,
        mode: HostedSurfaceMode,
    ) -> Result<HostedGpuSurface, HostedGpuError> {
        self.create_surface_with_mode_policy(
            window,
            want_transparent,
            mode,
            SurfacePresentationPolicy::Auto,
        )
    }
    /// Create a secondary surface with an explicit colour-presentation policy
    /// and native surface mode.
    pub fn create_surface_with_mode_policy(
        &self,
        window: Arc<dyn winit::window::Window>,
        want_transparent: bool,
        mode: HostedSurfaceMode,
        policy: SurfacePresentationPolicy,
    ) -> Result<HostedGpuSurface, HostedGpuError> {
        let target = HostedSurfaceTarget::new(mode, window.clone())?;
        self.create_surface_with_target_policy(window, want_transparent, target, policy)
    }
    /// Rebind a surface onto these GPU resources in place, keeping its window
    /// or composition target. See [`HostedGpuSurface::rebind`].
    pub fn recreate_surface(&self, surface: &mut HostedGpuSurface) -> Result<(), HostedGpuError> {
        #[cfg(target_os = "windows")]
        if surface.target.mode() == HostedSurfaceMode::WindowsComposition
            && self.adapter_info().backend != wgpu::Backend::Dx12
        {
            return Err(HostedGpuError::Adapter(
                "DirectComposition requires the shared DX12 device".into(),
            ));
        }
        let raw = surface
            .target
            .create_surface(&self.instance, surface.window.clone())?;
        surface.rebind(raw, &self.gpu)
    }
    fn create_surface_with_target_policy(
        &self,
        window: Arc<dyn winit::window::Window>,
        want_transparent: bool,
        target: HostedSurfaceTarget,
        policy: SurfacePresentationPolicy,
    ) -> Result<HostedGpuSurface, HostedGpuError> {
        #[cfg(target_os = "windows")]
        if target.mode() == HostedSurfaceMode::WindowsComposition
            && self.adapter_info().backend != wgpu::Backend::Dx12
        {
            return Err(HostedGpuError::Adapter(
                "DirectComposition requires the shared DX12 device".into(),
            ));
        }
        let surface = target.create_surface(&self.instance, window.clone())?;
        let capabilities = surface.get_capabilities(__framework::adapter(&self.gpu));
        configure_surface(
            window,
            surface,
            &capabilities,
            &self.gpu,
            want_transparent,
            target,
            policy,
        )
    }
    /// Resize a secondary surface from its current native window size.
    ///
    /// This is the preferred facade for surfaces owned by this shared GPU
    /// context. Call it before acquiring a frame when a host handles resize
    /// events outside the standard scene host.
    pub fn resize_surface(&self, surface: &mut HostedGpuSurface) {
        surface.resize(&self.gpu);
    }
    pub(crate) fn acquire(
        &self,
        surface: &mut HostedGpuSurface,
    ) -> Result<SurfaceFrame, HostedGpuError> {
        surface.acquire_frame(&self.instance, &self.gpu)
    }
    #[cfg(feature = "wgpu-interop")]
    pub fn acquire_surface_frame(
        &self,
        surface: &mut HostedGpuSurface,
    ) -> Result<HostedSurfaceFrame, HostedGpuError> {
        self.acquire(surface).map(Into::into)
    }
    pub(crate) fn present_frame(&self, frame: wgpu::SurfaceTexture) {
        __framework::present_with_submission_lock(
            &self.gpu,
            __framework::PresentKind::Window,
            || {
                __framework::queue(&self.gpu).present(frame);
            },
        );
    }

    pub(crate) fn present_frame_with_damage(
        &self,
        frame: wgpu::SurfaceTexture,
        dirty_rects: &[[u32; 4]],
    ) {
        __framework::present_with_submission_lock(
            &self.gpu,
            __framework::PresentKind::Window,
            || {
                __framework::queue(&self.gpu).present_with_damage(frame, dirty_rects);
            },
        );
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn present(&self, frame: wgpu::SurfaceTexture) {
        self.present_frame(frame);
    }
    /// Apply a reconfiguration deferred by a suboptimal frame once that frame
    /// has been presented, without waiting for another redraw.
    pub(crate) fn apply_pending_reconfigure(&self, surface: &mut HostedGpuSurface) {
        if surface.needs_reconfigure {
            surface.reconfigure(&self.gpu);
        }
    }
    pub(crate) fn abandon_frame(
        &self,
        surface: &mut HostedGpuSurface,
        frame: wgpu::SurfaceTexture,
    ) {
        drop(frame);
        surface.needs_recovery = true;
    }
    #[cfg(feature = "wgpu-interop")]
    pub fn discard_surface_frame(
        &self,
        surface: &mut HostedGpuSurface,
        frame: wgpu::SurfaceTexture,
    ) {
        self.abandon_frame(surface, frame);
    }
}

fn configure_surface(
    window: Arc<dyn winit::window::Window>,
    surface: wgpu::Surface<'static>,
    _capabilities: &wgpu::SurfaceCapabilities,
    gpu: &GpuContext,
    want_transparent: bool,
    target: HostedSurfaceTarget,
    policy: SurfacePresentationPolicy,
) -> Result<HostedGpuSurface, HostedGpuError> {
    let raw = window.surface_size();
    let options = surface_bootstrap_options(target.mode(), policy, want_transparent);
    let (configuration, profile, hdr_info, live_present_mode) =
        bootstrap_surface_config_raw(&surface, gpu, (raw.width, raw.height), &options)?;
    let format = profile_format(profile);
    __framework::with_submission_lock(gpu, || {
        surface.configure(__framework::device(gpu), &configuration);
    });
    target.commit()?;
    record_surface_hdr(profile, &hdr_info);
    Ok(HostedGpuSurface {
        window,
        surface,
        target,
        needs_target_commit: false,
        needs_recovery: false,
        needs_reconfigure: false,
        format,
        profile,
        hdr_info,
        configuration,
        want_transparent,
        alpha_recreate_attempted: false,
        live_present_mode,
        continuous_redraw: false,
        configure_generation: 1,
    })
}

/// The half of creating a device that has to happen on the window's thread:
/// the instance and the window's surface. What it hands off is `Send`, so the
/// adapter and device request — the part that can take seconds — can run on
/// another thread while the window's event loop keeps turning.
pub(crate) struct DeviceRequest {
    instance: wgpu::Instance,
    surface: wgpu::Surface<'static>,
    required_features: wgpu::Features,
    /// The backends `instance` was created for, to enumerate.
    backends: wgpu::Backends,
    choice: GpuAdapterChoice,
    power_preference: GpuPowerPreference,
    backend_policy: GpuBackendPolicy,
}

/// A device and the surface it was chosen for, not yet configured.
pub(crate) struct AcquiredDevice {
    shared: HostedGpuShared,
    surface: wgpu::Surface<'static>,
    capabilities: wgpu::SurfaceCapabilities,
    format: wgpu::TextureFormat,
}

impl AcquiredDevice {
    pub(crate) fn gpu(&self) -> &GpuContext {
        &self.shared.gpu
    }

    pub(crate) fn scene_profile(&self) -> ScenePresentationProfile {
        let profile = resolve_surface_profile_with_format_support(
            SurfacePresentationPolicy::Auto,
            &self.capabilities,
            false,
            |format| {
                self.shared
                    .gpu
                    .supports_render_format(__framework::format_from_wgpu(format))
            },
        )
        .map(|profile| profile.scene_profile())
        .unwrap_or_else(|| {
            ScenePresentationProfile::sdr(__framework::format_from_wgpu(self.format))
        });
        nana_ui_renderer::__framework::negotiate_presentation_for_gpu(&self.shared.gpu, profile)
            .unwrap_or(profile)
    }
}

/// A primary window whose surface waits for its device; see [`DeviceRequest`].
pub(crate) struct PendingPrimarySurface {
    window: Arc<dyn winit::window::Window>,
    target: HostedSurfaceTarget,
    want_transparent: bool,
    policy: SurfacePresentationPolicy,
}

impl PendingPrimarySurface {
    /// Creates the surface target and the surface on the window's thread.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn begin_with_policy(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        want_transparent: bool,
        mode: HostedSurfaceMode,
        policy: SurfacePresentationPolicy,
        choice: GpuAdapterChoice,
        power_preference: GpuPowerPreference,
        backend_policy: GpuBackendPolicy,
    ) -> Result<(Self, DeviceRequest), HostedGpuError> {
        let target = HostedSurfaceTarget::new(mode, window.clone())?;
        let request = DeviceRequest::new(
            window.clone(),
            required_features,
            &target,
            choice,
            power_preference,
            backend_policy,
        )?;
        Ok((
            Self {
                window,
                target,
                want_transparent,
                policy,
            },
            request,
        ))
    }

    /// Configures the surface on the device, back on the window's thread.
    pub(crate) fn finish(self, device: AcquiredDevice) -> Result<HostedGpuContext, HostedGpuError> {
        let primary = configure_surface(
            self.window,
            device.surface,
            &device.capabilities,
            &device.shared.gpu,
            self.want_transparent,
            self.target,
            self.policy,
        )?;
        Ok(HostedGpuContext {
            shared: device.shared,
            primary,
        })
    }
}

impl DeviceRequest {
    fn new(
        window: Arc<dyn winit::window::Window>,
        required_features: wgpu::Features,
        target: &HostedSurfaceTarget,
        choice: GpuAdapterChoice,
        power_preference: GpuPowerPreference,
        backend_policy: GpuBackendPolicy,
    ) -> Result<Self, HostedGpuError> {
        #[allow(unused_mut)]
        let mut backends = wgpu::Backends::from_env().unwrap_or_default();
        #[cfg(target_os = "windows")]
        if target.mode() == HostedSurfaceMode::WindowsComposition {
            backends &= wgpu::Backends::DX12;
            if backends.is_empty() {
                return Err(HostedGpuError::Adapter(
                    "DirectComposition requires the DX12 backend".into(),
                ));
            }
        }
        let instance = wgpu::Instance::new(instance_descriptor(backends));
        let surface = target.create_surface(&instance, window)?;
        Ok(Self {
            instance,
            surface,
            required_features,
            backends,
            choice,
            power_preference,
            backend_policy,
        })
    }

    /// Chooses the adapter for the surface and requests the device. Runs on
    /// any thread.
    pub(crate) async fn acquire(self) -> Result<AcquiredDevice, HostedGpuError> {
        let Self {
            instance,
            surface,
            required_features,
            backends,
            choice,
            power_preference,
            backend_policy,
        } = self;
        let adapters = instance.enumerate_adapters(backends).await;
        let compatible = on_preferred_backend(
            adapters
                .into_iter()
                .filter(|adapter| adapter.is_surface_supported(&surface))
                .collect(),
            preferred_backend(backend_policy),
            |adapter: &wgpu::Adapter| adapter.get_info().backend,
        );
        let infos: Vec<GpuAdapterInfo> = compatible
            .iter()
            .map(|adapter| adapter_info_from_wgpu(&adapter.get_info()))
            .collect();
        let summaries: Vec<AdapterCapabilitySummary> = compatible
            .iter()
            .map(|adapter| adapter_capability_summary(adapter, &surface))
            .collect();
        let env_name = std::env::var("WGPU_ADAPTER_NAME").ok();
        let power = wgpu::PowerPreference::from_env()
            .unwrap_or_else(|| gpu_power_to_wgpu(power_preference));
        let (picked, mut requested_missing) =
            pick_adapter_with_capabilities(&infos, &summaries, &choice, env_name.as_deref(), power);
        // An adapter the program asked for that cannot make a device is
        // passed over for the automatic one, not a failed start.
        let mut chosen = None;
        if let (Some(index), GpuAdapterChoice::Matching(_)) = (picked, &choice)
            && !requested_missing
        {
            match request_shared_device(&compatible[index], required_features).await {
                Ok(device) => chosen = Some((index, device)),
                Err(_) => requested_missing = true,
            }
        }
        let (active, adapter, (device, queue)) = match chosen {
            Some((index, device)) => (Some(index), compatible[index].clone(), device),
            None => {
                let index = if requested_missing {
                    automatic_adapter_with_capabilities(
                        &infos,
                        &summaries,
                        env_name.as_deref(),
                        power,
                    )
                } else {
                    picked
                };
                let adapter = match index {
                    Some(index) => compatible[index].clone(),
                    None => {
                        if !compatible.is_empty() {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE
                            );
                            return Err(HostedGpuError::Adapter(
                                "no surface-compatible GPU adapter supports a renderable surface format"
                                    .into(),
                            ));
                        }
                        let adapter = wgpu::util::initialize_adapter_from_env_or_default(
                            &instance,
                            Some(&surface),
                        )
                        .await
                        .map_err(|error| {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE
                            );
                            HostedGpuError::Adapter(error.to_string())
                        })?;
                        if !adapter_capability_summary(&adapter, &surface)
                            .has_renderable_surface_format
                        {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE
                            );
                            return Err(HostedGpuError::Adapter(
                                "selected GPU adapter has no renderable surface format".into(),
                            ));
                        }
                        adapter
                    }
                };
                let device = request_shared_device(&adapter, required_features)
                    .await
                    .map_err(|error| HostedGpuError::Device(error.to_string()))?;
                let info = adapter_info_from_wgpu(&adapter.get_info());
                let active = index.or_else(|| infos.iter().position(|known| *known == info));
                (active, adapter, device)
            }
        };
        let capabilities = surface.get_capabilities(&adapter);
        let format = preferred_surface_format_for_adapter(&adapter, &capabilities.formats)
            .ok_or_else(|| {
                nana_diagnostics::event!(nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE);
                HostedGpuError::SurfaceHasNoFormats
            })?;
        let bootstrapped = bootstrapped_device_from_wgpu(instance, adapter, device, queue);
        let (instance, _adapter, gpu, _) = bootstrapped_device_into_parts(bootstrapped);
        let mut shared = HostedGpuShared::adopt(instance, gpu);
        shared.choice = choice;
        shared.power_preference = power_preference;
        shared.backend_policy = backend_policy;
        shared.selection = Arc::new(GpuAdapterSelection {
            adapters: infos,
            active,
            requested_missing,
        });
        Ok(AcquiredDevice {
            shared,
            surface,
            capabilities,
            format,
        })
    }
}

/// What acquiring a surface texture produced.
pub(crate) enum SurfaceFrame {
    Ready(wgpu::SurfaceTexture),
    Retry,
    Skipped,
}

/// [`SurfaceFrame`] for hosts that drive a surface themselves.
#[cfg(feature = "wgpu-interop")]
pub enum HostedSurfaceFrame {
    Ready(wgpu::SurfaceTexture),
    Retry,
    Skipped,
}

#[cfg(feature = "wgpu-interop")]
impl From<SurfaceFrame> for HostedSurfaceFrame {
    fn from(frame: SurfaceFrame) -> Self {
        match frame {
            SurfaceFrame::Ready(texture) => Self::Ready(texture),
            SurfaceFrame::Retry => Self::Retry,
            SurfaceFrame::Skipped => Self::Skipped,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostedGpuError {
    SurfaceCreation(String),
    Adapter(String),
    Device(String),
    SurfaceHasNoFormats,
    SurfaceFormatChanged { expected: GpuTextureFormat },
    SurfaceValidation,
}

impl fmt::Display for HostedGpuError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SurfaceCreation(message) => {
                write!(formatter, "failed to create surface: {message}")
            }
            Self::Adapter(message) => write!(formatter, "failed to select GPU adapter: {message}"),
            Self::Device(message) => write!(formatter, "failed to create GPU device: {message}"),
            Self::SurfaceHasNoFormats => formatter.write_str("surface has no texture formats"),
            Self::SurfaceFormatChanged { expected } => write!(
                formatter,
                "recovered surface does not support renderer format {expected:?}"
            ),
            Self::SurfaceValidation => formatter.write_str("surface acquisition failed validation"),
        }
    }
}

impl std::error::Error for HostedGpuError {}

/// Failure starting or running the Nana Scene host event loop.
#[derive(Debug)]
pub enum HostedRunError {
    EventLoop(winit::error::EventLoopError),
    Startup(String),
}

impl fmt::Display for HostedRunError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EventLoop(error) => write!(formatter, "hosted event loop failed: {error}"),
            Self::Startup(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for HostedRunError {}

impl From<SurfaceBootstrapError> for HostedGpuError {
    fn from(error: SurfaceBootstrapError) -> Self {
        match error {
            SurfaceBootstrapError::Adapter(msg) => Self::Adapter(msg),
            SurfaceBootstrapError::Device(msg) => Self::Device(msg),
            SurfaceBootstrapError::Surface(msg) => Self::SurfaceCreation(msg),
            SurfaceBootstrapError::SurfaceHasNoFormats => Self::SurfaceHasNoFormats,
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "windows")]
    use super::dx12_shader_compiler;
    use super::{
        GpuBackendPolicy, SurfacePresentationPolicy, alpha_mode_needs_surface_recreate,
        live_resize_policy_change, preferred_alpha_mode, preferred_live_present_mode,
        preferred_surface_format, profile_color_space, profile_format,
        resolve_surface_profile_internal, resolve_surface_profile_with_format_support,
        steady_frame_latency, surface_profile_changed, surface_size_changed,
    };
    use nana_ui_renderer::SurfaceProfileFallback;

    #[cfg(target_os = "windows")]
    #[test]
    fn composition_requires_premultiplied_alpha_even_for_opaque_windows() {
        use super::{HostedSurfaceMode, surface_alpha};
        use wgpu::CompositeAlphaMode::{Opaque, PostMultiplied, PreMultiplied};
        assert_eq!(
            surface_alpha(
                HostedSurfaceMode::WindowsComposition,
                &[Opaque, PreMultiplied],
                false
            )
            .unwrap(),
            PreMultiplied
        );
        assert!(
            surface_alpha(
                HostedSurfaceMode::WindowsComposition,
                &[Opaque, PostMultiplied],
                true
            )
            .is_err()
        );
        assert_eq!(
            surface_alpha(HostedSurfaceMode::Window, &[Opaque, PreMultiplied], false).unwrap(),
            Opaque
        );
    }

    #[test]
    fn surface_preferences_preserve_transparency_and_srgb() {
        assert_eq!(
            preferred_alpha_mode(
                &[
                    wgpu::CompositeAlphaMode::Opaque,
                    wgpu::CompositeAlphaMode::PostMultiplied,
                ],
                true,
            ),
            wgpu::CompositeAlphaMode::PostMultiplied
        );
        assert_eq!(
            preferred_alpha_mode(
                &[
                    wgpu::CompositeAlphaMode::Opaque,
                    wgpu::CompositeAlphaMode::PostMultiplied,
                ],
                false,
            ),
            wgpu::CompositeAlphaMode::Opaque
        );
        assert_eq!(
            preferred_surface_format(&[
                wgpu::TextureFormat::Bgra8Unorm,
                wgpu::TextureFormat::Bgra8UnormSrgb,
            ]),
            Some(wgpu::TextureFormat::Bgra8UnormSrgb)
        );
    }

    #[test]
    fn capability_table_resolves_sdr_p3_and_hdr_with_deterministic_fallbacks() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
                Row {
                    format: F::Bgra8Unorm,
                    color_spaces: S::DISPLAY_P3,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &caps, false)
                    .unwrap()
            ),
            C::Srgb
        );
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(
                    SurfacePresentationPolicy::WideGamut,
                    &caps,
                    false
                )
                .unwrap()
            ),
            C::DisplayP3
        );
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(SurfacePresentationPolicy::Hdr, &caps, false)
                    .unwrap()
            ),
            C::ExtendedSrgb
        );
        let no_hdr = wgpu::SurfaceCapabilities {
            format_capabilities: vec![Row {
                format: F::Bgra8Unorm,
                color_spaces: S::DISPLAY_P3,
            }],
            formats: vec![F::Bgra8Unorm],
            ..caps
        };
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(SurfacePresentationPolicy::Hdr, &no_hdr, false)
                    .unwrap()
            ),
            C::DisplayP3
        );
        let p3_float = wgpu::SurfaceCapabilities {
            formats: vec![F::Bgra8UnormSrgb, F::Rgba16Float],
            format_capabilities: vec![
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::DISPLAY_P3,
                },
            ],
            ..no_hdr
        };
        let p3 = resolve_surface_profile_internal(
            SurfacePresentationPolicy::WideGamut,
            &p3_float,
            false,
        )
        .unwrap();
        assert_eq!(profile_format(p3), F::Rgba16Float);
        assert_eq!(profile_color_space(p3), C::DisplayP3);
        assert_eq!(p3.fallback, None);

        let hdr_p3 = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgba16Float],
            format_capabilities: vec![Row {
                format: F::Rgba16Float,
                color_spaces: S::EXTENDED_DISPLAY_P3,
            }],
            ..p3_float
        };
        let hdr_p3 =
            resolve_surface_profile_internal(SurfacePresentationPolicy::Hdr, &hdr_p3, false)
                .unwrap();
        assert_eq!(profile_format(hdr_p3), F::Rgba16Float);
        assert_eq!(profile_color_space(hdr_p3), C::ExtendedDisplayP3);
        assert_eq!(
            hdr_p3.fallback,
            Some(SurfaceProfileFallback::CapabilityUnavailable)
        );
    }

    #[test]
    fn explicit_pq_and_hlg_require_matching_surface_capabilities() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm, F::Rgba16Float, F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Rgb10a2Unorm,
                    color_spaces: S::BT2100_PQ | S::BT2100_HLG,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB_LINEAR,
                },
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let pq = resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &caps, false)
            .unwrap();
        assert_eq!(profile_format(pq), F::Rgb10a2Unorm);
        assert_eq!(profile_color_space(pq), C::Bt2100Pq);
        assert_eq!(pq.fallback, None);

        let hlg = resolve_surface_profile_internal(SurfacePresentationPolicy::HdrHlg, &caps, false)
            .unwrap();
        assert_eq!(profile_format(hlg), F::Rgb10a2Unorm);
        assert_eq!(profile_color_space(hlg), C::Bt2100Hlg);
        assert_eq!(hlg.fallback, None);

        // PQ and HLG are opt-in; ordinary Hdr remains the scRGB path.
        let hdr =
            resolve_surface_profile_internal(SurfacePresentationPolicy::Hdr, &caps, false).unwrap();
        assert_eq!(profile_format(hdr), F::Rgba16Float);
        assert_eq!(profile_color_space(hdr), C::ExtendedSrgbLinear);
    }

    #[test]
    fn explicit_pq_hlg_fallback_is_hdr_first_and_excludes_transparent_output() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let hdr_and_sdr = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm, F::Rgba16Float, F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Rgb10a2Unorm,
                    // HLG is advertised, but this fixture intentionally has
                    // no PQ pair so an explicit PQ request must take the
                    // extended-linear fallback below.
                    color_spaces: S::BT2100_HLG,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB_LINEAR,
                },
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let fallback =
            resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &hdr_and_sdr, false)
                .unwrap();
        assert_eq!(profile_color_space(fallback), C::ExtendedSrgbLinear);
        assert_eq!(profile_format(fallback), F::Rgba16Float);
        assert_eq!(
            fallback.fallback,
            Some(SurfaceProfileFallback::CapabilityUnavailable)
        );

        let transparent =
            resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &hdr_and_sdr, true)
                .unwrap();
        assert_eq!(profile_color_space(transparent), C::ExtendedSrgbLinear);
        assert_eq!(profile_format(transparent), F::Rgba16Float);

        // A full-alpha fp16 PQ target is still valid for a transparent
        // surface when the provider advertises that exact pair; only the
        // two-alpha-bit 10-bit target above is excluded.
        let fp16_pq = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm, F::Rgba16Float, F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Rgb10a2Unorm,
                    color_spaces: S::BT2100_PQ,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::BT2100_PQ,
                },
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let transparent_fp16 =
            resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &fp16_pq, true)
                .unwrap();
        assert_eq!(profile_color_space(transparent_fp16), C::Bt2100Pq);
        assert_eq!(profile_format(transparent_fp16), F::Rgba16Float);
        assert_eq!(transparent_fp16.fallback, None);

        let pq_only = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm],
            format_capabilities: vec![Row {
                format: F::Rgb10a2Unorm,
                color_spaces: S::BT2100_PQ,
            }],
            ..hdr_and_sdr
        };
        assert!(
            resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &pq_only, true,)
                .is_none()
        );
    }

    #[test]
    fn split_capability_rows_for_one_format_are_union_matched() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm],
            format_capabilities: vec![
                Row {
                    format: F::Rgb10a2Unorm,
                    color_spaces: S::BT2100_PQ,
                },
                Row {
                    format: F::Rgb10a2Unorm,
                    color_spaces: S::BT2100_HLG,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &caps, false,)
                    .unwrap()
            ),
            C::Bt2100Pq
        );
        assert_eq!(
            profile_color_space(
                resolve_surface_profile_internal(SurfacePresentationPolicy::HdrHlg, &caps, false,)
                    .unwrap()
            ),
            C::Bt2100Hlg
        );
    }

    #[test]
    fn incomplete_capability_table_keeps_advertised_sdr_fallback() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            // Keep a valid default-SDR format in the legacy list even though
            // this synthetic table only contains the explicit HDR row.
            formats: vec![F::Bgra8UnormSrgb, F::Rgba16Float],
            format_capabilities: vec![Row {
                format: F::Rgba16Float,
                // The row is HDR, but only for HLG; this is intentionally
                // incomplete for an explicit PQ request.
                color_spaces: S::BT2100_HLG,
            }],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let resolved =
            resolve_surface_profile_internal(SurfacePresentationPolicy::HdrPq, &caps, false)
                .unwrap();
        assert_eq!(profile_format(resolved), F::Bgra8UnormSrgb);
        assert_eq!(profile_color_space(resolved), C::Srgb);
        assert_eq!(
            resolved.fallback,
            Some(SurfaceProfileFallback::CapabilityUnavailable)
        );
    }

    #[test]
    fn sdr_fallback_does_not_relabel_hdr_format_with_srgb_space() {
        use wgpu::{SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row, TextureFormat as F};
        let malformed = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgba16Float],
            format_capabilities: vec![Row {
                format: F::Rgba16Float,
                color_spaces: S::SRGB,
            }],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        assert!(
            resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &malformed, false,)
                .is_none()
        );
    }

    #[test]
    fn empty_capability_table_never_relabels_hdr_only_formats_as_srgb() {
        use wgpu::{SurfaceColorSpace as C, TextureFormat as F};
        let hdr_only = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgba16Float, F::Rgb10a2Unorm],
            format_capabilities: vec![],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        assert!(
            resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &hdr_only, false,)
                .is_none()
        );

        let mut with_sdr = hdr_only;
        with_sdr.formats.insert(0, F::Bgra8UnormSrgb);
        let resolved =
            resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &with_sdr, false)
                .unwrap();
        assert_eq!(profile_format(resolved), F::Bgra8UnormSrgb);
        assert_eq!(profile_color_space(resolved), C::Srgb);
    }

    #[test]
    fn equal_profiles_do_not_reconfigure() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Bgra8UnormSrgb],
            format_capabilities: vec![Row {
                format: F::Bgra8UnormSrgb,
                color_spaces: S::SRGB | S::DISPLAY_P3,
            }],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let p =
            resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &caps, false).unwrap();
        let p3 =
            resolve_surface_profile_internal(SurfacePresentationPolicy::WideGamut, &caps, false)
                .unwrap();
        assert_eq!(profile_format(p), F::Bgra8UnormSrgb);
        assert_eq!(profile_color_space(p), C::Srgb);
        assert_eq!(profile_color_space(p3), C::DisplayP3);
        assert!(!surface_profile_changed(p, p));
        assert!(surface_profile_changed(p, p3));
    }

    /// DXC is the one shipped beside the executable (or under its nested
    /// `runtime/` directory), named by full path; without it the compiler is
    /// FXC, whatever `PATH` holds, and an explicit `WGPU_DX12_COMPILER` wins
    /// over both.
    #[cfg(target_os = "windows")]
    #[test]
    fn dx12_uses_the_dxc_shipped_beside_the_executable() {
        use dx12_shader_compiler;

        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nana-dxc-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        assert!(matches!(
            dx12_shader_compiler(None, Some(&exe)),
            wgpu::Dx12Compiler::Fxc
        ));

        // Nested `runtime/dxcompiler.dll` is discovered when no top-level DLL exists.
        let runtime_dir = dir.join("runtime");
        std::fs::create_dir_all(&runtime_dir).unwrap();
        let runtime_dll = runtime_dir.join("dxcompiler.dll");
        std::fs::write(&runtime_dll, b"").unwrap();
        match dx12_shader_compiler(None, Some(&exe)) {
            wgpu::Dx12Compiler::DynamicDxc { dxc_path } => {
                assert_eq!(std::path::Path::new(&dxc_path), runtime_dll);
            }
            other => panic!("expected runtime DXC, got {other:?}"),
        }

        // A DLL directly beside the executable takes precedence over `runtime/`.
        let dll = dir.join("dxcompiler.dll");
        std::fs::write(&dll, b"").unwrap();
        match dx12_shader_compiler(None, Some(&exe)) {
            wgpu::Dx12Compiler::DynamicDxc { dxc_path } => {
                assert_eq!(std::path::Path::new(&dxc_path), dll);
            }
            other => panic!("expected the shipped DXC, got {other:?}"),
        }
        assert!(matches!(
            dx12_shader_compiler(Some(wgpu::Dx12Compiler::Fxc), Some(&exe)),
            wgpu::Dx12Compiler::Fxc
        ));
        assert!(matches!(
            dx12_shader_compiler(None, None),
            wgpu::Dx12Compiler::Fxc
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A program that asks for composition on a host device that is not DX12
    /// cannot have it: the device is already built, so there is no narrowing
    /// left to do, and the caller has to hear that it is getting the plain
    /// path instead.
    ///
    /// An embedded bootstrap also creates no instance of its own — the
    /// embedder's device is the one that will be used — so the capability
    /// answer costs nothing there.
    #[test]
    fn an_embedded_host_only_offers_composition_on_dx12() {
        use super::GpuBootstrap;

        let vulkan = GpuBootstrap::probe(Some(wgpu::Backend::Vulkan));
        assert!(!vulkan.composition_available());

        let dx12 = GpuBootstrap::probe(Some(wgpu::Backend::Dx12));
        assert_eq!(dx12.composition_available(), cfg!(target_os = "windows"));

        // A process that never asked is offered nothing.
        let plain = GpuBootstrap::plain();
        assert!(!plain.composition_available());
    }

    /// A composition-capable process runs on DX12 whenever an adapter there
    /// can present the window, even when the first enumerated one is Vulkan
    /// and no window is composed; without such an adapter it keeps the rest.
    #[test]
    fn a_composition_capable_process_picks_its_adapter_from_dx12() {
        use super::{on_preferred_backend, preferred_backend};
        use GpuBackendPolicy;
        use wgpu::Backend::{Dx12, Vulkan};

        let preferred = preferred_backend(GpuBackendPolicy::CompositionCapable);
        assert_eq!(preferred, cfg!(target_os = "windows").then_some(Dx12));
        assert_eq!(preferred_backend(GpuBackendPolicy::Plain), None);

        let adapters = vec![
            ("dgpu", Vulkan),
            ("igpu", Vulkan),
            ("dgpu", Dx12),
            ("igpu", Dx12),
        ];
        let narrowed = on_preferred_backend(adapters.clone(), Some(Dx12), |a| a.1);
        assert_eq!(narrowed, vec![("dgpu", Dx12), ("igpu", Dx12)]);
        assert_eq!(
            on_preferred_backend(adapters.clone(), None, |a| a.1),
            adapters
        );

        let vulkan_only = vec![("dgpu", Vulkan)];
        assert_eq!(
            on_preferred_backend(vulkan_only.clone(), Some(Dx12), |a| a.1),
            vulkan_only
        );
    }

    #[test]
    fn an_opaque_only_surface_is_rebuilt_for_alpha_at_most_once() {
        use wgpu::CompositeAlphaMode::{Auto, Opaque, PostMultiplied, PreMultiplied};
        // Windows DX12 reports an HWND surface's alpha modes from the target
        // kind, so the rebuilt surface advertises Opaque again. Only the first
        // attempt can work, and nothing re-grants it.
        assert!(alpha_mode_needs_surface_recreate(true, &[Opaque], false));
        assert!(alpha_mode_needs_surface_recreate(true, &[], false));
        assert!(!alpha_mode_needs_surface_recreate(true, &[Opaque], true));
        assert!(!alpha_mode_needs_surface_recreate(false, &[Opaque], false));
        for offered in [PreMultiplied, PostMultiplied, Auto] {
            assert!(
                !alpha_mode_needs_surface_recreate(true, &[Opaque, offered], false),
                "{offered:?} composites alpha, so the surface is already usable"
            );
        }
    }

    #[test]
    fn identical_drawable_sizes_do_not_need_a_new_swapchain() {
        assert!(!surface_size_changed((1280, 720), (1280, 720)));
        assert!(surface_size_changed((1280, 720), (1281, 720)));
        assert!(!surface_size_changed((1280, 720), (0, 720)));
        assert!(!surface_size_changed((1280, 720), (1280, 0)));
    }

    #[test]
    fn live_resize_prefers_unblocked_present_when_the_surface_advertises_it() {
        assert_eq!(
            preferred_live_present_mode(&[
                wgpu::PresentMode::Fifo,
                wgpu::PresentMode::Mailbox,
                wgpu::PresentMode::Immediate,
            ]),
            wgpu::PresentMode::Mailbox
        );
        assert_eq!(
            preferred_live_present_mode(&[wgpu::PresentMode::Fifo, wgpu::PresentMode::Immediate,]),
            wgpu::PresentMode::Immediate
        );
        assert_eq!(
            preferred_live_present_mode(&[wgpu::PresentMode::AutoVsync]),
            wgpu::PresentMode::AutoVsync
        );
    }

    #[test]
    fn continuous_dx12_and_live_resize_queue_one_more_frame() {
        use nana_gpu::GpuBackend::{Dx12, Metal, Vulkan};

        // Idle and on-demand windows keep latency 1 on every backend.
        for backend in [Dx12, Vulkan, Metal] {
            assert_eq!(steady_frame_latency(false, false, backend), 1);
            assert_eq!(steady_frame_latency(true, false, backend), 2);
        }
        // Only a continuously redrawing DX12 window queues the extra frame.
        assert_eq!(steady_frame_latency(false, true, Dx12), 2);
        assert_eq!(steady_frame_latency(false, true, Vulkan), 1);
        assert_eq!(steady_frame_latency(false, true, Metal), 1);
        // Entering continuous redraw reconfigures once, to latency 2.
        assert_eq!(
            live_resize_policy_change(
                wgpu::PresentMode::Mailbox,
                1,
                wgpu::PresentMode::Mailbox,
                steady_frame_latency(false, true, Dx12),
            ),
            Some((wgpu::PresentMode::Mailbox, 2))
        );
        // A continuous window leaving a live resize stays at 2: no
        // reconfigure when the gesture ends.
        assert_eq!(
            live_resize_policy_change(
                wgpu::PresentMode::Mailbox,
                2,
                wgpu::PresentMode::Mailbox,
                steady_frame_latency(false, true, Dx12),
            ),
            None
        );
    }

    #[test]
    fn live_resize_policy_reconfigures_once_per_session_and_back() {
        use wgpu::PresentMode;

        // Entering live from a stale AutoVsync configuration switches to the
        // cached unblocked mode and extra latency before the first moved frame.
        assert_eq!(
            live_resize_policy_change(PresentMode::AutoVsync, 1, PresentMode::Mailbox, 2),
            Some((PresentMode::Mailbox, 2))
        );
        // Steady live frames keep the same configuration, so prepare_frame
        // never reconfigures mid-gesture.
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 2, PresentMode::Mailbox, 2),
            None
        );
        // Leaving live keeps Mailbox and restores latency 1 exactly once.
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 2, PresentMode::Mailbox, 1),
            Some((PresentMode::Mailbox, 1))
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 1, PresentMode::Mailbox, 1),
            None
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::AutoVsync, 1, PresentMode::Mailbox, 1),
            Some((PresentMode::Mailbox, 1))
        );
        // A surface without an unblocked present mode keeps AutoVsync; only
        // the latency changes, once per side of the gesture.
        assert_eq!(
            live_resize_policy_change(PresentMode::AutoVsync, 1, PresentMode::AutoVsync, 2),
            Some((PresentMode::AutoVsync, 2))
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::AutoVsync, 2, PresentMode::AutoVsync, 1),
            Some((PresentMode::AutoVsync, 1))
        );
    }

    #[test]
    fn transparent_pq_and_hlg_report_transparency_incompatible_and_wide_gamut_fallback_keeps_float_working()
     {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgb10a2Unorm, F::Rgba16Float, F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Rgb10a2Unorm,
                    color_spaces: S::BT2100_PQ | S::BT2100_HLG,
                },
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB_LINEAR,
                },
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![
                wgpu::CompositeAlphaMode::Opaque,
                wgpu::CompositeAlphaMode::PreMultiplied,
            ],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        for policy in [
            SurfacePresentationPolicy::HdrPq,
            SurfacePresentationPolicy::HdrHlg,
        ] {
            let resolved = resolve_surface_profile_internal(policy, &caps, true).unwrap();
            assert_eq!(profile_color_space(resolved), C::ExtendedSrgbLinear);
            assert_eq!(profile_format(resolved), F::Rgba16Float);
            assert_eq!(
                resolved.fallback,
                Some(SurfaceProfileFallback::TransparencyIncompatible)
            );
        }

        let sdr_only = wgpu::SurfaceCapabilities {
            formats: vec![F::Bgra8UnormSrgb],
            format_capabilities: vec![Row {
                format: F::Bgra8UnormSrgb,
                color_spaces: S::SRGB,
            }],
            ..caps
        };
        let wide_fallback = resolve_surface_profile_internal(
            SurfacePresentationPolicy::WideGamut,
            &sdr_only,
            false,
        )
        .unwrap();
        assert_eq!(profile_color_space(wide_fallback), C::Srgb);
        assert_eq!(
            wide_fallback.fallback,
            Some(SurfaceProfileFallback::CapabilityUnavailable)
        );
        assert_eq!(
            wide_fallback.scene_profile().working_format(),
            nana_gpu::GpuTextureFormat::RGBA16_FLOAT
        );

        let hdr_profile = resolve_surface_profile_internal(
            SurfacePresentationPolicy::Hdr,
            &wgpu::SurfaceCapabilities {
                formats: vec![F::Rgba16Float],
                format_capabilities: vec![Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB_LINEAR,
                }],
                present_modes: vec![wgpu::PresentMode::Fifo],
                alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
                usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
            },
            false,
        )
        .unwrap();
        assert_eq!(
            super::resolve_tone_map_headroom(hdr_profile, &wgpu::DisplayHdrInfo::default()),
            16.0
        );
        assert_eq!(
            super::resolve_tone_map_headroom(wide_fallback, &wgpu::DisplayHdrInfo::default()),
            1.0
        );
    }

    #[test]
    fn surface_profile_negotiation_skips_unrenderable_formats() {
        use wgpu::{
            SurfaceColorSpace as C, SurfaceColorSpaces as S, SurfaceFormatCapabilities as Row,
            TextureFormat as F,
        };
        let caps = wgpu::SurfaceCapabilities {
            formats: vec![F::Rgba16Float, F::Bgra8UnormSrgb],
            format_capabilities: vec![
                Row {
                    format: F::Rgba16Float,
                    color_spaces: S::EXTENDED_SRGB_LINEAR,
                },
                Row {
                    format: F::Bgra8UnormSrgb,
                    color_spaces: S::SRGB,
                },
            ],
            present_modes: vec![wgpu::PresentMode::Fifo],
            alpha_modes: vec![wgpu::CompositeAlphaMode::Opaque],
            usages: wgpu::TextureUsages::RENDER_ATTACHMENT,
        };
        let resolved = resolve_surface_profile_with_format_support(
            SurfacePresentationPolicy::Hdr,
            &caps,
            false,
            |format| format != F::Rgba16Float,
        )
        .unwrap();
        assert_eq!(profile_format(resolved), F::Bgra8UnormSrgb);
        assert_eq!(profile_color_space(resolved), C::Srgb);
        assert_eq!(
            resolved.fallback,
            Some(SurfaceProfileFallback::CapabilityUnavailable)
        );
        assert!(
            resolve_surface_profile_with_format_support(
                SurfacePresentationPolicy::Auto,
                &caps,
                false,
                |_| false,
            )
            .is_none()
        );
    }
}
