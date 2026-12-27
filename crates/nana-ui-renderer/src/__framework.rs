//! Internal framework bridge for `nana-ui-host-desktop` and `nana-ui`.
//!
//! Consumers outside NanaUI's framework crates must not depend on items here;
//! `scripts/check-engine-boundary.py` enforces this boundary.

pub use crate::gpu_adapter::AdapterCapabilitySummary;
pub use crate::host_diagnostics::{
    PresentationClock, frame_presented, poll_completions, record_refresh_rate, window_opened,
};
pub use crate::native_content::{
    NativeContentMirror, NativeContentRenderer, NativeContentSync, scene_has_native_content,
};
pub use crate::output::driver::flush_presentation;
pub use crate::output::driver::frame_driver::{
    DirectPresentation, HostRevisionInputs, PreparedPresentation, PresentationFrameDriver,
    RecordedPresentation, RecordedRetained, compute_host_revision,
};
pub use crate::output::window_output::{
    OutputStep, RecordedOutput, WindowOutputState, output_profile,
};
#[cfg(feature = "packaged-resources")]
pub use crate::packaged_resources::{
    SplashLogoValidator, package_manifest, read_splash_logo, start, start_with_splash_validator,
};
pub use crate::presentation::{
    CompositionAvailability, PLATFORM_HAS_COMPOSITION_TARGET, ResolvedSurfaceTarget,
    SURFACE_HANDOFF_OVERLAP, SurfaceHandoff, SurfaceHandoffAction, resolve_window_surface_target,
    window_surface_request,
};
pub use crate::runtime_host::{
    FrameSchedule, capture_input, observe_input, perform_accessibility_action,
};
pub use crate::scene_paint::icon_raster::{rasterize_shapes_rgba, rasterize_svg_rgba};
pub use crate::scene_paint::url_texture_cache::UrlTextureCache;
pub use crate::scene_paint::{
    SubpixelOrder, SurfaceCursor, TargetPainted, negotiate_presentation_for_gpu, pack_linear,
};
pub use crate::window_service::{
    Control, CreateReply, HostWindowRequest, Request, WindowRequestReceiver,
    handle_headless_host_request, validate_descriptor, validate_popup_anchor, validate_size,
};

use std::any::Any;
use std::future::Future;
use std::sync::Arc;

use nana_gpu::{GpuBackend, GpuContext, GpuTextureFormat};
use nana_ui_headless::program::HeadlessProgramContext;
use nana_ui_headless::tasks::TaskPool;
use nana_ui_platform::{
    MaterialEffect, MaterialOutcome, SharedFetchHost, SharedStore, SurfacePresentationPolicy,
    SystemAppearance, WindowGeometry, WindowId, WindowShadowOutcome,
};

pub fn automatic_adapter_with_capabilities(
    adapters: &[crate::GpuAdapterInfo],
    summaries: &[AdapterCapabilitySummary],
    env_name: Option<&str>,
    power: wgpu::PowerPreference,
) -> Option<usize> {
    crate::gpu_adapter::automatic_adapter_with_capabilities(adapters, summaries, env_name, power)
}

pub fn pick_adapter_with_capabilities(
    adapters: &[crate::GpuAdapterInfo],
    summaries: &[AdapterCapabilitySummary],
    choice: &crate::GpuAdapterChoice,
    env_name: Option<&str>,
    power: wgpu::PowerPreference,
) -> (Option<usize>, bool) {
    crate::gpu_adapter::pick_adapter_with_capabilities(adapters, summaries, choice, env_name, power)
}

pub fn gpu_power_to_wgpu(pref: crate::GpuPowerPreference) -> wgpu::PowerPreference {
    pref.to_wgpu()
}

pub fn record_adapter(info: &wgpu::AdapterInfo) {
    crate::host_diagnostics::record_adapter(info);
}

pub fn record_surface_hdr(profile: crate::ResolvedSurfaceProfile, info: &wgpu::DisplayHdrInfo) {
    crate::host_diagnostics::record_surface_hdr(profile, info);
}

pub fn watch_submission(queue: &wgpu::Queue) {
    crate::host_diagnostics::watch_submission(queue);
}

pub fn composition_available_for_backend(
    policy: crate::GpuBackendPolicy,
    backend: wgpu::Backend,
) -> CompositionAvailability {
    CompositionAvailability::for_backend(policy, backend)
}

pub fn demote_unpresentable(
    applied: MaterialOutcome,
    alpha_mode: wgpu::CompositeAlphaMode,
    backend: wgpu::Backend,
) -> MaterialOutcome {
    crate::presentation::demote_unpresentable(applied, alpha_mode, backend)
}

pub const fn surface_alpha_mode_from_wgpu(
    mode: wgpu::CompositeAlphaMode,
) -> crate::SurfaceAlphaMode {
    crate::presentation::surface_alpha_mode_from_wgpu(mode)
}

pub fn surface_present_mode_from_wgpu(mode: wgpu::PresentMode) -> crate::SurfacePresentMode {
    crate::window_service::surface_present_mode_from_wgpu(mode)
}

pub fn surface_present_mode_to_wgpu(mode: crate::SurfacePresentMode) -> wgpu::PresentMode {
    crate::window_service::surface_present_mode_to_wgpu(mode)
}

pub fn resolve_surface_profile_internal(
    requested: SurfacePresentationPolicy,
    capabilities: &wgpu::SurfaceCapabilities,
    transparent: bool,
) -> Option<crate::ResolvedSurfaceProfile> {
    crate::surface_profile::resolve_surface_profile_internal(requested, capabilities, transparent)
}

pub fn resolve_surface_profile_with_format_support(
    requested: SurfacePresentationPolicy,
    capabilities: &wgpu::SurfaceCapabilities,
    transparent: bool,
    supports_format: impl Fn(wgpu::TextureFormat) -> bool,
) -> Option<crate::ResolvedSurfaceProfile> {
    crate::surface_profile::resolve_surface_profile_with_format_support(
        requested,
        capabilities,
        transparent,
        supports_format,
    )
}

pub fn profile_format(profile: crate::ResolvedSurfaceProfile) -> wgpu::TextureFormat {
    profile.format
}

pub fn profile_color_space(profile: crate::ResolvedSurfaceProfile) -> wgpu::SurfaceColorSpace {
    profile.color_space
}

pub fn resolve_presentation_with_shadow(
    requested: MaterialEffect,
    applied: MaterialOutcome,
    alpha_mode: wgpu::CompositeAlphaMode,
    backend: wgpu::Backend,
    target: ResolvedSurfaceTarget,
    shadow: WindowShadowOutcome,
    chrome_policy: Option<Arc<dyn Any + Send + Sync>>,
) -> crate::ResolvedWindowPresentation {
    crate::ResolvedWindowPresentation::resolve_with_shadow(
        requested,
        applied,
        alpha_mode,
        backend,
        target,
        shadow,
        chrome_policy,
    )
}

pub fn presentation_resolved_target(
    presentation: &crate::ResolvedWindowPresentation,
) -> ResolvedSurfaceTarget {
    presentation.resolved_target()
}

pub fn texture_subscription_observes(
    sub: &crate::TextureSubscription,
    registry: &crate::HostTextureRegistry,
) -> bool {
    sub.observes(registry)
}

pub fn window_service_channel(
    wake: Arc<dyn Fn() + Send + Sync>,
) -> (crate::WindowService, WindowRequestReceiver) {
    crate::WindowService::channel(wake)
}

pub fn window_service_handle(service: &crate::WindowService, id: WindowId) -> crate::WindowHandle {
    service.handle(id)
}

pub fn paint_onto(
    painter: &mut crate::SceneWgpuPainter,
    request: crate::PaintRequest<'_>,
    held: Option<&SurfaceCursor>,
) -> Result<(crate::PaintOutcome, TargetPainted), crate::ScenePaintError> {
    painter.paint_onto(request, held)
}

pub fn painter_take_url_cache(painter: &mut crate::SceneWgpuPainter) -> UrlTextureCache {
    painter.take_url_cache()
}

pub fn painter_restore_url_cache(painter: &mut crate::SceneWgpuPainter, cache: UrlTextureCache) {
    painter.restore_url_cache(cache);
}

pub fn painter_refresh_image_resources(painter: &mut crate::SceneWgpuPainter) -> bool {
    painter.refresh_image_resources()
}

pub fn painter_retire_resource_fetch_host(
    painter: &mut crate::SceneWgpuPainter,
    host: &SharedFetchHost,
) {
    painter.retire_resource_fetch_host(host);
}

pub fn painter_try_select_presentation(
    painter: &mut crate::SceneWgpuPainter,
    presentation: crate::ScenePresentationProfile,
) -> Result<(), crate::ScenePaintError> {
    painter.try_select_presentation(presentation)
}

pub fn painter_retain_presentations(
    painter: &mut crate::SceneWgpuPainter,
    presentations: &[crate::ScenePresentationProfile],
) {
    painter.retain_presentations(presentations);
}

#[cfg(all(test, target_vendor = "apple"))]
pub fn prewarm_window_output_for_msl_regen(gpu: &GpuContext) {
    crate::output::window_output::prewarm_for_msl_regen(gpu);
}

#[cfg(all(test, target_vendor = "apple"))]
pub fn prewarm_native_content_for_msl_regen(gpu: &GpuContext) {
    crate::native_content::NativeContentRenderer::prewarm_for_msl_regen(gpu);
}

pub fn instance_descriptor(backends: wgpu::Backends) -> wgpu::InstanceDescriptor {
    crate::surface_bootstrap::instance_descriptor(backends)
}

#[cfg(target_os = "windows")]
pub fn dx12_shader_compiler(
    from_env: Option<wgpu::Dx12Compiler>,
    exe: Option<&std::path::Path>,
) -> wgpu::Dx12Compiler {
    crate::surface_bootstrap::dx12_shader_compiler(from_env, exe)
}

pub fn request_shared_device(
    adapter: &wgpu::Adapter,
    required_features: wgpu::Features,
) -> impl Future<Output = Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError>> + '_ {
    crate::surface_bootstrap::request_shared_device(adapter, required_features)
}

pub fn shared_device_features(
    available: wgpu::Features,
    requested: wgpu::Features,
) -> wgpu::Features {
    crate::surface_bootstrap::shared_device_features(available, requested)
}

pub fn parse_disabled_wgpu_features(raw: &str) -> wgpu::Features {
    crate::surface_bootstrap::parse_disabled_wgpu_features(raw)
}

pub fn adapter_backend(backend: wgpu::Backend) -> GpuBackend {
    crate::surface_bootstrap::adapter_backend(backend)
}

pub fn adapter_supports_render_format(
    adapter: &wgpu::Adapter,
    format: wgpu::TextureFormat,
) -> bool {
    crate::surface_bootstrap::adapter_supports_render_format(adapter, format)
}

pub fn adapter_capability_summary(
    adapter: &wgpu::Adapter,
    surface: &wgpu::Surface<'_>,
) -> AdapterCapabilitySummary {
    crate::surface_bootstrap::adapter_capability_summary(adapter, surface)
}

pub fn preferred_surface_format(formats: &[wgpu::TextureFormat]) -> Option<wgpu::TextureFormat> {
    crate::surface_bootstrap::preferred_surface_format(formats)
}

pub fn preferred_surface_format_for_adapter(
    adapter: &wgpu::Adapter,
    formats: &[wgpu::TextureFormat],
) -> Option<wgpu::TextureFormat> {
    crate::surface_bootstrap::preferred_surface_format_for_adapter(adapter, formats)
}

pub fn preferred_backend(policy: crate::GpuBackendPolicy) -> Option<wgpu::Backend> {
    crate::surface_bootstrap::preferred_backend(policy)
}

pub fn on_preferred_backend<A>(
    adapters: Vec<A>,
    preferred: Option<wgpu::Backend>,
    backend: impl Fn(&A) -> wgpu::Backend,
) -> Vec<A> {
    crate::surface_bootstrap::on_preferred_backend(adapters, preferred, backend)
}

pub fn resolve_tone_map_headroom(
    profile: crate::ResolvedSurfaceProfile,
    hdr_info: &wgpu::DisplayHdrInfo,
) -> f32 {
    crate::surface_bootstrap::resolve_tone_map_headroom(profile, hdr_info)
}

pub fn reference_white_nits(hdr_info: &wgpu::DisplayHdrInfo) -> f32 {
    crate::surface_bootstrap::reference_white_nits(hdr_info)
}

pub fn extended_linear_white(white_nits: f32) -> f32 {
    crate::surface_bootstrap::extended_linear_white(white_nits)
}

pub fn preferred_alpha_mode(
    modes: &[wgpu::CompositeAlphaMode],
    want_transparent: bool,
) -> wgpu::CompositeAlphaMode {
    crate::surface_bootstrap::preferred_alpha_mode(modes, want_transparent)
}

pub fn clamp_surface_extent(size: (u32, u32), max_dimension_2d: u32) -> (u32, u32) {
    crate::surface_bootstrap::clamp_surface_extent(size, max_dimension_2d)
}

pub fn surface_size_changed(configured: (u32, u32), inner: (u32, u32)) -> bool {
    crate::surface_bootstrap::surface_size_changed(configured, inner)
}

pub fn steady_frame_latency(live: bool, continuous: bool, backend: GpuBackend) -> u32 {
    crate::surface_bootstrap::steady_frame_latency(live, continuous, backend)
}

pub fn live_resize_policy_change(
    current_present_mode: wgpu::PresentMode,
    current_frame_latency: u32,
    live_present_mode: wgpu::PresentMode,
    frame_latency: u32,
) -> Option<(wgpu::PresentMode, u32)> {
    crate::surface_bootstrap::live_resize_policy_change(
        current_present_mode,
        current_frame_latency,
        live_present_mode,
        frame_latency,
    )
}

pub fn preferred_live_present_mode(modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    crate::surface_bootstrap::preferred_live_present_mode(modes)
}

pub fn alpha_mode_needs_surface_recreate(
    want_transparent: bool,
    advertised: &[wgpu::CompositeAlphaMode],
    already_attempted: bool,
) -> bool {
    crate::surface_bootstrap::alpha_mode_needs_surface_recreate(
        want_transparent,
        advertised,
        already_attempted,
    )
}

pub fn surface_alpha_encoding(
    opaque: bool,
    viewport: &crate::ScenePaintViewport,
    profile: crate::ScenePresentationProfile,
    has_native_content: bool,
) -> crate::AlphaEncoding {
    crate::surface_bootstrap::surface_alpha_encoding(opaque, viewport, profile, has_native_content)
}

pub fn bootstrapped_device_from_wgpu(
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
) -> crate::BootstrappedDevice {
    crate::BootstrappedDevice::from_wgpu_internal(instance, adapter, device, queue)
}

pub fn bootstrapped_device_into_parts(
    device: crate::BootstrappedDevice,
) -> (
    wgpu::Instance,
    wgpu::Adapter,
    GpuContext,
    Arc<crate::GpuAdapterSelection>,
) {
    device.into_parts_internal()
}

pub fn bootstrap_surface_config_raw(
    surface: &wgpu::Surface<'_>,
    gpu: &GpuContext,
    physical_size: (u32, u32),
    options: &crate::SurfaceBootstrapOptions,
) -> Result<
    (
        wgpu::SurfaceConfiguration,
        crate::ResolvedSurfaceProfile,
        wgpu::DisplayHdrInfo,
        wgpu::PresentMode,
    ),
    crate::SurfaceBootstrapError,
> {
    let internal = crate::surface_bootstrap::bootstrap_surface_config_internal(
        surface,
        gpu,
        physical_size,
        options,
    )?;
    Ok((
        internal.configuration,
        internal.profile,
        internal.hdr_info,
        internal.live_present_mode,
    ))
}

pub fn paint_options_for_surface_profile_raw(
    config: &wgpu::SurfaceConfiguration,
    profile: crate::ResolvedSurfaceProfile,
    hdr_info: &wgpu::DisplayHdrInfo,
) -> crate::ScenePaintOptions {
    crate::surface_bootstrap::paint_options_for_surface_profile_internal(config, profile, hdr_info)
}

#[allow(clippy::too_many_arguments)]
pub fn new_program_context<Message: Send + 'static>(
    window_id: WindowId,
    geometry: WindowGeometry,
    gpu: GpuContext,
    presentation: crate::ResolvedWindowPresentation,
    composition_work: crate::CompositionWork,
    dispatch: Arc<dyn Fn(WindowId, Message) + Send + Sync>,
    tasks: TaskPool<Message>,
    system_appearance: Option<SystemAppearance>,
    startup: crate::StartupHandle,
) -> crate::RuntimeProgramContext<Message> {
    crate::RuntimeProgramContext::new(
        window_id,
        geometry,
        gpu,
        presentation,
        composition_work,
        dispatch,
        tasks,
        system_appearance,
        startup,
    )
}

pub fn program_context_from_headless<Message: Send + 'static>(
    base: &HeadlessProgramContext<Message>,
    gpu: &GpuContext,
) -> crate::RuntimeProgramContext<Message> {
    crate::RuntimeProgramContext::from_headless(base, gpu)
}

pub fn program_context_with_reduced_motion<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    reduced: bool,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_reduced_motion(reduced)
}

pub fn program_context_with_high_contrast<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    high_contrast: bool,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_high_contrast(high_contrast)
}

pub fn program_context_with_reduced_transparency<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    reduced: bool,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_reduced_transparency(reduced)
}

pub fn program_context_with_text_scale<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    scale: Option<f32>,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_text_scale(scale)
}

pub fn program_context_with_content_zoom<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    zoom: f32,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_content_zoom(zoom)
}

pub fn program_context_with_store<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    store: SharedStore,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_store(store)
}

pub fn program_context_with_gpu_adapters<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    adapters: Arc<crate::GpuAdapterSelection>,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_gpu_adapters(adapters)
}

pub fn program_context_with_windows<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    windows: &crate::WindowService,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_windows(windows)
}

pub fn program_context_with_presentation_work<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    work: crate::PresentationWork,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_presentation_work(work)
}

pub fn program_context_with_shadow_work<Message: Send + 'static>(
    ctx: crate::RuntimeProgramContext<Message>,
    work: nana_ui_platform::WindowShadowWork,
) -> crate::RuntimeProgramContext<Message> {
    ctx.with_shadow_work(work)
}

pub fn default_gpu_view_format_supported(format: GpuTextureFormat) -> bool {
    let _ = format;
    true
}

pub fn surface_cursor_for_test(tag: u64) -> SurfaceCursor {
    SurfaceCursor::for_test(tag)
}

pub fn surface_cursor_for_test_on(stream: u64, tag: u64) -> SurfaceCursor {
    SurfaceCursor::for_test_on(stream, tag)
}

pub fn surface_cursor_test_tag(cursor: &SurfaceCursor) -> u64 {
    cursor.test_tag()
}

pub fn scene_gpu_renderer_retained_revision(
    registry: &crate::SceneGpuRendererRegistry,
    scene: &nana_ui_scene::UiScene,
) -> Option<u64> {
    registry.retained_revision(scene)
}

pub fn scene_resource_producer_retained_revision(
    registry: &crate::SceneResourceProducerRegistry,
    scene: &nana_ui_scene::UiScene,
) -> (bool, Option<u64>) {
    registry.retained_revision(scene)
}

pub fn window_output_frame_resend_requested(frame: &crate::output::WindowOutputFrame) -> bool {
    frame.resend_requested()
}

pub fn output_surface_id_next() -> crate::output::OutputSurfaceId {
    crate::output::OutputSurfaceId::next()
}

pub fn output_trace_mark_failed(trace: &mut crate::output::OutputTraceSnapshot) {
    trace.mark_failed();
}

pub fn output_trace_observe_deferred(
    trace: &mut crate::output::OutputTraceSnapshot,
    work: crate::output::OutputWorkObservation,
    reason: crate::output::OutputTraceDeferral,
    emit_metrics: bool,
) {
    trace.observe_deferred(work, reason, emit_metrics);
}

pub fn output_trace_observe_presented(
    trace: &mut crate::output::OutputTraceSnapshot,
    extent: [u32; 2],
    format: GpuTextureFormat,
    device_generation: nana_gpu::DeviceGeneration,
    resource_generation: u64,
    waits: Option<crate::output::OutputTraceWait>,
) {
    trace.observe_presented(
        extent,
        format,
        device_generation,
        resource_generation,
        waits,
    );
}

pub fn effective_presentation_profile_for_frame(
    profile: &crate::scene_paint::ScenePresentationProfile,
    scene: &nana_ui_scene::UiScene,
    clear_color: [f32; 4],
    host_textures: Option<&crate::HostTextureRegistry>,
) -> crate::scene_paint::ScenePresentationProfile {
    (*profile).effective_for_frame(scene, clear_color, host_textures)
}
