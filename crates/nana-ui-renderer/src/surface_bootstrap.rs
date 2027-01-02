//! Shared WGPU instance, adapter, device, surface configuration, and
//! presentation-options bootstrap for desktop, mobile, and offscreen hosts.

use std::sync::Arc;

use nana_gpu::{__framework, GpuBackend, GpuContext};
use nana_ui_platform::SurfacePresentationPolicy;

use crate::gpu_adapter::{
    AdapterCapabilitySummary, GpuAdapterChoice, GpuAdapterInfo, GpuAdapterSelection,
    GpuPowerPreference, automatic_adapter_with_capabilities, pick_adapter_with_capabilities,
};
use crate::{
    AlphaEncoding, GpuBackendPolicy, ResolvedSurfaceProfile, ScenePaintOptions, ScenePaintViewport,
    ScenePresentationColorSpace, ScenePresentationParameters, ScenePresentationProfile,
};

/// Options controlling shared WGPU device, adapter, and surface bootstrap.
#[derive(Debug, Clone)]
pub struct SurfaceBootstrapOptions {
    /// Whether the surface composites with alpha (transparent window or camera
    /// underlay).
    pub transparent: bool,
    /// Requested colour space and dynamic range policy for the surface.
    pub presentation_policy: SurfacePresentationPolicy,
    /// Adapter selection preference.
    pub adapter_choice: GpuAdapterChoice,
    /// Preferred GPU power tier for automatic adapter selection.
    pub power_preference: GpuPowerPreference,
    /// Process-wide backend policy (e.g. Windows composition vs plain).
    pub backend_policy: GpuBackendPolicy,
    /// Label attached to the created WGPU device.
    pub label: &'static str,
    /// Initial `desired_maximum_frame_latency` configured on the surface.
    pub desired_maximum_frame_latency: u32,
    /// Prefer `Fifo` present mode first (mobile/vsync-paced hosts) instead of
    /// unblocked `Mailbox -> Immediate -> AutoVsync` (desktop live-resize).
    pub prefer_fifo: bool,
    /// Require `CompositeAlphaMode::PreMultiplied` (Windows DirectComposition).
    pub require_premultiplied_alpha: bool,
}

impl Default for SurfaceBootstrapOptions {
    fn default() -> Self {
        Self {
            transparent: false,
            presentation_policy: SurfacePresentationPolicy::Auto,
            adapter_choice: GpuAdapterChoice::Automatic,
            power_preference: GpuPowerPreference::default(),
            backend_policy: GpuBackendPolicy::Plain,
            label: "NanaUI shared device",
            desired_maximum_frame_latency: 1,
            prefer_fifo: false,
            require_premultiplied_alpha: false,
        }
    }
}

impl SurfaceBootstrapOptions {
    pub fn mobile(transparent: bool, presentation_policy: SurfacePresentationPolicy) -> Self {
        Self {
            transparent,
            presentation_policy,
            label: "nana-mobile-host",
            desired_maximum_frame_latency: 2,
            prefer_fifo: true,
            ..Self::default()
        }
    }
}

/// Errors returned while bootstrapping a WGPU instance, device, or surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SurfaceBootstrapError {
    Adapter(String),
    Device(String),
    Surface(String),
    SurfaceHasNoFormats,
}

impl std::fmt::Display for SurfaceBootstrapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Adapter(msg) => write!(f, "failed to select GPU adapter: {msg}"),
            Self::Device(msg) => write!(f, "failed to create GPU device: {msg}"),
            Self::Surface(msg) => write!(f, "failed to configure surface: {msg}"),
            Self::SurfaceHasNoFormats => f.write_str("surface has no compatible texture formats"),
        }
    }
}

impl std::error::Error for SurfaceBootstrapError {}

/// A bootstrapped shared WGPU device paired with its [`GpuContext`] and
/// [`GpuAdapterSelection`].
pub struct BootstrappedDevice {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    gpu: GpuContext,
    selection: Arc<GpuAdapterSelection>,
}

impl BootstrappedDevice {
    /// Adopt an existing WGPU instance, adapter, device, and queue without
    /// requesting a new one.
    #[cfg(feature = "wgpu-interop")]
    pub fn from_wgpu(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        Self::from_wgpu_internal(instance, adapter, device, queue)
    }

    pub(crate) fn from_wgpu_internal(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
    ) -> Self {
        let info = GpuAdapterInfo::from_wgpu(&adapter.get_info());
        let gpu = __framework::adopt_tracking_loss(adapter.clone(), device, queue);
        let selection = Arc::new(GpuAdapterSelection {
            adapters: vec![info],
            active: Some(0),
            requested_missing: false,
        });
        Self {
            instance,
            adapter,
            gpu,
            selection,
        }
    }

    /// Request a windowless/offscreen GPU context using shared device feature
    /// negotiation and DX12 shader-compiler resolution.
    #[cfg(feature = "wgpu-interop")]
    pub async fn request_windowless(
        backends: wgpu::Backends,
        required_features: wgpu::Features,
        options: &SurfaceBootstrapOptions,
    ) -> Result<Self, SurfaceBootstrapError> {
        Self::request_windowless_internal(backends, required_features, options).await
    }

    pub(crate) async fn request_windowless_internal(
        backends: wgpu::Backends,
        required_features: wgpu::Features,
        options: &SurfaceBootstrapOptions,
    ) -> Result<Self, SurfaceBootstrapError> {
        let instance = wgpu::Instance::new(instance_descriptor(backends));
        let adapters = instance.enumerate_adapters(backends).await;
        let infos: Vec<GpuAdapterInfo> = adapters
            .iter()
            .map(|adapter| GpuAdapterInfo::from_wgpu(&adapter.get_info()))
            .collect();
        let power =
            wgpu::PowerPreference::from_env().unwrap_or_else(|| options.power_preference.to_wgpu());
        let adapter =
            if let Some(index) = pick_adapter_windowless(&infos, &options.adapter_choice, power) {
                adapters[index].clone()
            } else {
                wgpu::util::initialize_adapter_from_env_or_default(&instance, None)
                    .await
                    .map_err(|e| SurfaceBootstrapError::Adapter(e.to_string()))?
            };
        let (device, queue) =
            request_shared_device_with_label(&adapter, required_features, options.label, false)
                .await
                .map_err(|e| SurfaceBootstrapError::Device(e.to_string()))?;
        let gpu = __framework::adopt_tracking_loss(adapter.clone(), device, queue);
        let active_info = GpuAdapterInfo::from_wgpu(&adapter.get_info());
        let active = infos.iter().position(|known| *known == active_info);
        Ok(Self {
            instance,
            adapter,
            gpu,
            selection: Arc::new(GpuAdapterSelection {
                adapters: infos,
                active,
                requested_missing: false,
            }),
        })
    }

    /// Request a GPU device compatible with `surface` using shared adapter
    /// selection and feature negotiation.
    #[cfg(feature = "wgpu-interop")]
    pub async fn request_for_surface(
        instance: wgpu::Instance,
        surface: &wgpu::Surface<'_>,
        backends: wgpu::Backends,
        required_features: wgpu::Features,
        options: &SurfaceBootstrapOptions,
        adapter_limits: bool,
    ) -> Result<Self, SurfaceBootstrapError> {
        Self::request_for_surface_internal(
            instance,
            surface,
            backends,
            required_features,
            options,
            adapter_limits,
        )
        .await
    }

    pub(crate) async fn request_for_surface_internal(
        instance: wgpu::Instance,
        surface: &wgpu::Surface<'_>,
        backends: wgpu::Backends,
        required_features: wgpu::Features,
        options: &SurfaceBootstrapOptions,
        adapter_limits: bool,
    ) -> Result<Self, SurfaceBootstrapError> {
        let adapters = instance.enumerate_adapters(backends).await;
        let compatible = on_preferred_backend(
            adapters
                .into_iter()
                .filter(|adapter| adapter.is_surface_supported(surface))
                .collect(),
            preferred_backend(options.backend_policy),
            |adapter: &wgpu::Adapter| adapter.get_info().backend,
        );
        let infos: Vec<GpuAdapterInfo> = compatible
            .iter()
            .map(|adapter| GpuAdapterInfo::from_wgpu(&adapter.get_info()))
            .collect();
        let summaries: Vec<AdapterCapabilitySummary> = compatible
            .iter()
            .map(|adapter| adapter_capability_summary(adapter, surface))
            .collect();
        let env_name = std::env::var("WGPU_ADAPTER_NAME").ok();
        let power =
            wgpu::PowerPreference::from_env().unwrap_or_else(|| options.power_preference.to_wgpu());
        let (picked, mut requested_missing) = pick_adapter_with_capabilities(
            &infos,
            &summaries,
            &options.adapter_choice,
            env_name.as_deref(),
            power,
        );
        let mut chosen = None;
        if let (Some(index), GpuAdapterChoice::Matching(_)) = (picked, &options.adapter_choice)
            && !requested_missing
        {
            match request_shared_device_with_label(
                &compatible[index],
                required_features,
                options.label,
                adapter_limits,
            )
            .await
            {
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
                            return Err(SurfaceBootstrapError::Adapter(
                                "no surface-compatible GPU adapter supports a renderable surface format"
                                    .into(),
                            ));
                        }
                        let adapter = wgpu::util::initialize_adapter_from_env_or_default(
                            &instance,
                            Some(surface),
                        )
                        .await
                        .map_err(|error| {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE
                            );
                            SurfaceBootstrapError::Adapter(error.to_string())
                        })?;
                        if !adapter_capability_summary(&adapter, surface)
                            .has_renderable_surface_format
                        {
                            nana_diagnostics::event!(
                                nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE
                            );
                            return Err(SurfaceBootstrapError::Adapter(
                                "selected GPU adapter has no renderable surface format".into(),
                            ));
                        }
                        adapter
                    }
                };
                let device = request_shared_device_with_label(
                    &adapter,
                    required_features,
                    options.label,
                    adapter_limits,
                )
                .await
                .map_err(|error| SurfaceBootstrapError::Device(error.to_string()))?;
                let info = GpuAdapterInfo::from_wgpu(&adapter.get_info());
                let active = index.or_else(|| infos.iter().position(|known| *known == info));
                (active, adapter, device)
            }
        };
        let gpu = __framework::adopt_tracking_loss(adapter.clone(), device, queue);
        Ok(Self {
            instance,
            adapter,
            gpu,
            selection: Arc::new(GpuAdapterSelection {
                adapters: infos,
                active,
                requested_missing,
            }),
        })
    }

    pub fn gpu(&self) -> &GpuContext {
        &self.gpu
    }

    pub fn adapter_selection(&self) -> Arc<GpuAdapterSelection> {
        Arc::clone(&self.selection)
    }

    pub fn into_gpu(self) -> GpuContext {
        self.gpu
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn adapter(&self) -> &wgpu::Adapter {
        &self.adapter
    }

    #[cfg(feature = "wgpu-interop")]
    pub fn into_parts(
        self,
    ) -> (
        wgpu::Instance,
        wgpu::Adapter,
        GpuContext,
        Arc<GpuAdapterSelection>,
    ) {
        (self.instance, self.adapter, self.gpu, self.selection)
    }

    pub(crate) fn into_parts_internal(
        self,
    ) -> (
        wgpu::Instance,
        wgpu::Adapter,
        GpuContext,
        Arc<GpuAdapterSelection>,
    ) {
        (self.instance, self.adapter, self.gpu, self.selection)
    }
}

fn pick_adapter_windowless(
    infos: &[GpuAdapterInfo],
    choice: &GpuAdapterChoice,
    power: wgpu::PowerPreference,
) -> Option<usize> {
    if let GpuAdapterChoice::Matching(id) = choice
        && let Some(idx) = infos.iter().position(|info| id.matches(info))
    {
        return Some(idx);
    }
    let _ = power;
    (!infos.is_empty()).then_some(0)
}

/// Output of [`bootstrap_surface_config`].
#[cfg(feature = "wgpu-interop")]
pub struct BootstrappedSurfaceConfig {
    pub configuration: wgpu::SurfaceConfiguration,
    pub profile: ResolvedSurfaceProfile,
    pub hdr_info: wgpu::DisplayHdrInfo,
    pub live_present_mode: wgpu::PresentMode,
}

pub(crate) struct InternalBootstrappedSurfaceConfig {
    pub(crate) configuration: wgpu::SurfaceConfiguration,
    pub(crate) profile: ResolvedSurfaceProfile,
    pub(crate) hdr_info: wgpu::DisplayHdrInfo,
    pub(crate) live_present_mode: wgpu::PresentMode,
}

/// Negotiate a [`wgpu::SurfaceConfiguration`], [`ResolvedSurfaceProfile`], and
/// advisory [`wgpu::DisplayHdrInfo`] for `surface` and `gpu`.
#[cfg(feature = "wgpu-interop")]
pub fn bootstrap_surface_config(
    surface: &wgpu::Surface<'_>,
    gpu: &GpuContext,
    physical_size: (u32, u32),
    options: &SurfaceBootstrapOptions,
) -> Result<BootstrappedSurfaceConfig, SurfaceBootstrapError> {
    let internal = bootstrap_surface_config_internal(surface, gpu, physical_size, options)?;
    Ok(BootstrappedSurfaceConfig {
        configuration: internal.configuration,
        profile: internal.profile,
        hdr_info: internal.hdr_info,
        live_present_mode: internal.live_present_mode,
    })
}

pub(crate) fn bootstrap_surface_config_internal(
    surface: &wgpu::Surface<'_>,
    gpu: &GpuContext,
    physical_size: (u32, u32),
    options: &SurfaceBootstrapOptions,
) -> Result<InternalBootstrappedSurfaceConfig, SurfaceBootstrapError> {
    let adapter = __framework::adapter(gpu);
    let capabilities = surface.get_capabilities(adapter);
    let profile = crate::surface_profile::resolve_surface_profile_with_format_support(
        options.presentation_policy,
        &capabilities,
        options.transparent,
        |format| gpu.supports_render_format(__framework::format_from_wgpu(format)),
    )
    .ok_or_else(|| {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::ADAPTER_INCOMPATIBLE);
        SurfaceBootstrapError::SurfaceHasNoFormats
    })?;
    if profile.fallback.is_some() {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
    }
    let hdr_info = surface.display_hdr_info(adapter);
    let (clamped_w, clamped_h) =
        clamp_surface_extent(physical_size, gpu.capabilities().max_texture_dimension_2d());
    let alpha_mode = if options.require_premultiplied_alpha {
        if capabilities
            .alpha_modes
            .contains(&wgpu::CompositeAlphaMode::PreMultiplied)
        {
            wgpu::CompositeAlphaMode::PreMultiplied
        } else {
            return Err(SurfaceBootstrapError::Surface(
                "DirectComposition requires premultiplied alpha".into(),
            ));
        }
    } else {
        preferred_alpha_mode(&capabilities.alpha_modes, options.transparent)
    };
    let live_present_mode = preferred_live_present_mode(&capabilities.present_modes);
    let present_mode = if options.prefer_fifo {
        preferred_fifo_present_mode(&capabilities.present_modes)
    } else {
        live_present_mode
    };
    let configuration = wgpu::SurfaceConfiguration {
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        format: profile.format,
        color_space: profile.color_space,
        width: clamped_w.max(1),
        height: clamped_h.max(1),
        present_mode,
        alpha_mode,
        view_formats: vec![],
        desired_maximum_frame_latency: options.desired_maximum_frame_latency.max(1),
    };
    Ok(InternalBootstrappedSurfaceConfig {
        configuration,
        profile,
        hdr_info,
        live_present_mode,
    })
}

/// Derive [`ScenePaintOptions`] from a configured surface and advisory HDR
/// metadata.
#[cfg(feature = "wgpu-interop")]
pub fn paint_options_for_surface_profile(
    config: &wgpu::SurfaceConfiguration,
    profile: ResolvedSurfaceProfile,
    hdr_info: &wgpu::DisplayHdrInfo,
) -> ScenePaintOptions {
    paint_options_for_surface_profile_internal(config, profile, hdr_info)
}

pub(crate) fn paint_options_for_surface_profile_internal(
    config: &wgpu::SurfaceConfiguration,
    profile: ResolvedSurfaceProfile,
    hdr_info: &wgpu::DisplayHdrInfo,
) -> ScenePaintOptions {
    let opaque = config.alpha_mode == wgpu::CompositeAlphaMode::Opaque
        && matches!(
            profile.scene_profile().color_space,
            ScenePresentationColorSpace::Srgb
        );
    let alpha = if opaque {
        AlphaEncoding::Linear
    } else {
        AlphaEncoding::Gamma
    };
    let headroom = resolve_tone_map_headroom(profile, hdr_info);
    let white_nits = reference_white_nits(hdr_info);
    ScenePaintOptions {
        alpha,
        text_aa: None,
        damage: None,
        presentation: ScenePresentationParameters::new(headroom, white_nits)
            .with_extended_linear_white(extended_linear_white(white_nits))
            .normalized(),
    }
}

/// Resolve the [`AlphaEncoding`] used for painting onto a window or matching
/// shared output target.
///
/// `NATIVE_CONTENT_RENDERER` openings on a non-opaque surface punch transparent
/// holes (`alpha = 0`) and therefore require `Gamma`.
pub(crate) fn surface_alpha_encoding(
    opaque: bool,
    viewport: &ScenePaintViewport,
    profile: ScenePresentationProfile,
    has_native_content: bool,
) -> AlphaEncoding {
    if opaque
        || (!has_native_content
            && viewport.clear
            && viewport.clear_color[3] >= 1.0 - 1.0e-5
            && matches!(profile.color_space, ScenePresentationColorSpace::Srgb))
    {
        AlphaEncoding::Linear
    } else {
        AlphaEncoding::Gamma
    }
}

/// Optional capabilities shared content producers on the host's device may use
/// when the adapter offers them.
pub(crate) const OPTIONAL_SHARED_DEVICE_FEATURES: wgpu::Features =
    wgpu::Features::DUAL_SOURCE_BLENDING
        .union(wgpu::Features::TEXTURE_COMPRESSION_BC)
        .union(wgpu::Features::TEXTURE_COMPRESSION_ASTC)
        .union(wgpu::Features::TEXTURE_STORAGE_RASTERIZER_ORDER)
        .union(wgpu::Features::SHADER_F16)
        .union(wgpu::Features::SUBGROUP)
        .union(wgpu::Features::TEXTURE_BINDING_ARRAY)
        .union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING)
        .union(wgpu::Features::PIPELINE_CACHE);

const ABLATABLE_ADVANCED_FEATURES: wgpu::Features =
    wgpu::Features::TEXTURE_STORAGE_RASTERIZER_ORDER
        .union(wgpu::Features::SHADER_F16)
        .union(wgpu::Features::SUBGROUP)
        .union(wgpu::Features::TEXTURE_BINDING_ARRAY)
        .union(wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING);

pub(crate) fn parse_disabled_wgpu_features(raw: &str) -> wgpu::Features {
    let mut disabled = wgpu::Features::empty();
    for token in raw.split([',', ';', ' ']) {
        match token.trim().to_ascii_lowercase().as_str() {
            "" => {}
            "rov"
            | "rasterizer_order"
            | "rasterizer-order"
            | "texture_storage_rasterizer_order" => {
                disabled |= wgpu::Features::TEXTURE_STORAGE_RASTERIZER_ORDER;
            }
            "f16" | "shader_f16" | "shader-f16" => {
                disabled |= wgpu::Features::SHADER_F16;
            }
            "subgroup" | "subgroups" => {
                disabled |= wgpu::Features::SUBGROUP;
            }
            "bindless" | "binding_array" | "binding-array" | "texture_binding_array" => {
                disabled |= wgpu::Features::TEXTURE_BINDING_ARRAY
                    | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
            }
            "non_uniform_indexing" | "non-uniform-indexing" => {
                disabled |=
                    wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING;
            }
            "all" => {
                disabled |= ABLATABLE_ADVANCED_FEATURES;
            }
            _ => {}
        }
    }
    disabled
}

fn disabled_wgpu_features_from_env() -> wgpu::Features {
    std::env::var("NANA_WGPU_DISABLE_FEATURES")
        .ok()
        .map(|raw| parse_disabled_wgpu_features(&raw))
        .unwrap_or_else(wgpu::Features::empty)
}

pub(crate) fn shared_device_features_with_disabled(
    available: wgpu::Features,
    requested: wgpu::Features,
    disabled: wgpu::Features,
) -> wgpu::Features {
    (available & (requested | OPTIONAL_SHARED_DEVICE_FEATURES)) & !disabled
}

pub(crate) fn shared_device_features(
    available: wgpu::Features,
    requested: wgpu::Features,
) -> wgpu::Features {
    shared_device_features_with_disabled(available, requested, disabled_wgpu_features_from_env())
}

pub(crate) fn instance_descriptor(backends: wgpu::Backends) -> wgpu::InstanceDescriptor {
    #[allow(unused_mut)]
    let mut descriptor = wgpu::InstanceDescriptor {
        backends,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    };
    #[cfg(target_os = "windows")]
    {
        descriptor.backend_options.dx12.shader_compiler = dx12_shader_compiler(
            wgpu::Dx12Compiler::from_env(),
            std::env::current_exe().ok().as_deref(),
        );
    }
    descriptor
}

#[cfg(target_os = "windows")]
pub(crate) fn dx12_shader_compiler(
    from_env: Option<wgpu::Dx12Compiler>,
    exe: Option<&std::path::Path>,
) -> wgpu::Dx12Compiler {
    if let Some(compiler) = from_env {
        return compiler;
    }
    let Some(dir) = exe.and_then(std::path::Path::parent) else {
        return wgpu::Dx12Compiler::Fxc;
    };
    [
        dir.join("dxcompiler.dll"),
        dir.join("runtime").join("dxcompiler.dll"),
    ]
    .into_iter()
    .find(|dll| dll.is_file())
    .and_then(|dll| dll.to_str().map(str::to_owned))
    .map_or(wgpu::Dx12Compiler::Fxc, |dxc_path| {
        wgpu::Dx12Compiler::DynamicDxc { dxc_path }
    })
}

pub(crate) async fn request_shared_device(
    adapter: &wgpu::Adapter,
    required_features: wgpu::Features,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    request_shared_device_with_label(
        adapter,
        required_features,
        "NanaUI hosted shared device",
        false,
    )
    .await
}

const DEFAULT_MAX_NON_SAMPLER_BINDINGS: u32 = 16_384;

fn shared_device_limits(adapter_limits: &wgpu::Limits, use_adapter_limits: bool) -> wgpu::Limits {
    if use_adapter_limits {
        adapter_limits.clone()
    } else {
        let mut limits = wgpu::Limits::default();
        // Built-in renderer pipelines do not use TEXTURE_BINDING_ARRAY; 16,384
        // leaves headroom for ~2,000-4,000 live bind groups while cutting DX12's
        // GeneralHeap 4x.
        limits.max_non_sampler_bindings =
            DEFAULT_MAX_NON_SAMPLER_BINDINGS.min(adapter_limits.max_non_sampler_bindings);
        limits
    }
}

fn shared_device_memory_hints() -> wgpu::MemoryHints {
    // Suballocate GPU-only resources in 4..=8 MiB blocks (4..=4 MiB host blocks
    // under wgpu-hal's half-size rule). In gpu-allocator (DX12 and Vulkan),
    // blocks double per active general block up to the max bound, and resources
    // larger than 8 MiB cleanly fall back to dedicated blocks without error.
    // Capping at 8 MiB prevents jumping to 16 MiB blocks when medium targets
    // overflow an 8 MiB block.
    wgpu::MemoryHints::Manual {
        suballocated_device_memory_block_size: (4 << 20)..(8 << 20),
    }
}

async fn request_shared_device_with_label(
    adapter: &wgpu::Adapter,
    required_features: wgpu::Features,
    label: &'static str,
    use_adapter_limits: bool,
) -> Result<(wgpu::Device, wgpu::Queue), wgpu::RequestDeviceError> {
    let required_limits = shared_device_limits(&adapter.limits(), use_adapter_limits);
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some(label),
            required_features: shared_device_features(adapter.features(), required_features)
                | __framework::precompiled_stage_features(adapter),
            required_limits,
            memory_hints: shared_device_memory_hints(),
            trace: wgpu::Trace::Off,
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
        })
        .await
}

pub(crate) fn preferred_backend(policy: GpuBackendPolicy) -> Option<wgpu::Backend> {
    (cfg!(target_os = "windows") && policy.wants_composition()).then_some(wgpu::Backend::Dx12)
}

pub(crate) fn on_preferred_backend<A>(
    adapters: Vec<A>,
    preferred: Option<wgpu::Backend>,
    backend: impl Fn(&A) -> wgpu::Backend,
) -> Vec<A> {
    match preferred {
        Some(preferred) if adapters.iter().any(|adapter| backend(adapter) == preferred) => adapters
            .into_iter()
            .filter(|adapter| backend(adapter) == preferred)
            .collect(),
        _ => adapters,
    }
}

pub(crate) fn adapter_backend(backend: wgpu::Backend) -> GpuBackend {
    match backend {
        wgpu::Backend::Noop => GpuBackend::Noop,
        wgpu::Backend::Vulkan => GpuBackend::Vulkan,
        wgpu::Backend::Metal => GpuBackend::Metal,
        wgpu::Backend::Dx12 => GpuBackend::Dx12,
        wgpu::Backend::Gl => GpuBackend::Gl,
        wgpu::Backend::BrowserWebGpu => GpuBackend::BrowserWebGpu,
    }
}

pub(crate) fn adapter_supports_render_format(
    adapter: &wgpu::Adapter,
    format: wgpu::TextureFormat,
) -> bool {
    if format.is_depth_stencil_format() {
        return false;
    }
    let features = adapter.features();
    if !features.contains(format.required_features()) {
        return false;
    }
    let downlevel = adapter.get_downlevel_capabilities().flags;
    let use_webgpu_table = !features
        .contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES)
        && downlevel.contains(wgpu::DownlevelFlags::WEBGPU_TEXTURE_FORMAT_SUPPORT);
    let format_features = if use_webgpu_table {
        format.guaranteed_format_features(features)
    } else {
        adapter.get_texture_format_features(format)
    };
    format_features
        .allowed_usages
        .contains(wgpu::TextureUsages::RENDER_ATTACHMENT)
}

pub(crate) fn adapter_capability_summary(
    adapter: &wgpu::Adapter,
    surface: &wgpu::Surface<'_>,
) -> AdapterCapabilitySummary {
    let info = adapter.get_info();
    let downlevel = adapter.get_downlevel_capabilities();
    let surface_caps = surface.get_capabilities(adapter);
    let has_renderable_surface_format = surface_caps
        .formats
        .iter()
        .copied()
        .any(|format| adapter_supports_render_format(adapter, format));
    AdapterCapabilitySummary {
        backend: adapter_backend(info.backend),
        supports_view_formats: downlevel.flags.contains(wgpu::DownlevelFlags::VIEW_FORMATS),
        has_renderable_surface_format,
    }
}

pub(crate) fn preferred_surface_format(
    formats: &[wgpu::TextureFormat],
) -> Option<wgpu::TextureFormat> {
    formats
        .iter()
        .copied()
        .find(wgpu::TextureFormat::is_srgb)
        .or_else(|| formats.first().copied())
}

pub(crate) fn preferred_surface_format_for_adapter(
    adapter: &wgpu::Adapter,
    formats: &[wgpu::TextureFormat],
) -> Option<wgpu::TextureFormat> {
    let renderable: Vec<wgpu::TextureFormat> = formats
        .iter()
        .copied()
        .filter(|&format| adapter_supports_render_format(adapter, format))
        .collect();
    let picked = preferred_surface_format(&renderable);
    if picked.is_some() && picked != preferred_surface_format(formats) {
        nana_diagnostics::event!(nana_diagnostics::framework::gpu::FORMAT_FALLBACK);
    }
    picked
}

pub(crate) fn resolve_tone_map_headroom(
    profile: ResolvedSurfaceProfile,
    hdr_info: &wgpu::DisplayHdrInfo,
) -> f32 {
    let default_headroom = if profile.is_hdr() {
        ScenePresentationParameters::default().headroom()
    } else {
        1.0
    };
    hdr_info
        .tone_map_headroom()
        .filter(|value| value.is_finite() && *value >= 1.0)
        .unwrap_or(default_headroom)
}

pub(crate) fn reference_white_nits(hdr_info: &wgpu::DisplayHdrInfo) -> f32 {
    hdr_info
        .luminance
        .and_then(|luminance| luminance.sdr_white_nits)
        .filter(|value| value.is_finite() && *value > 0.0)
        .unwrap_or(80.0)
}

pub(crate) fn extended_linear_white(reference_white_nits: f32) -> f32 {
    if cfg!(windows) {
        reference_white_nits / 80.0
    } else {
        1.0
    }
}

pub(crate) fn preferred_alpha_mode(
    modes: &[wgpu::CompositeAlphaMode],
    want_transparent: bool,
) -> wgpu::CompositeAlphaMode {
    if want_transparent {
        [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
            wgpu::CompositeAlphaMode::Inherit,
            wgpu::CompositeAlphaMode::Auto,
        ]
        .into_iter()
        .find(|mode| modes.contains(mode))
        .or_else(|| modes.first().copied())
        .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    } else if modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
        wgpu::CompositeAlphaMode::Opaque
    } else {
        modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Auto)
    }
}

pub(crate) fn clamp_surface_extent(size: (u32, u32), max_dimension_2d: u32) -> (u32, u32) {
    let cap = max_dimension_2d.max(1);
    (
        if size.0 == 0 { 0 } else { size.0.min(cap) },
        if size.1 == 0 { 0 } else { size.1.min(cap) },
    )
}

pub(crate) fn surface_size_changed(configured: (u32, u32), inner: (u32, u32)) -> bool {
    inner.0 > 0 && inner.1 > 0 && configured != inner
}

pub(crate) fn steady_frame_latency(live: bool, continuous: bool, backend: GpuBackend) -> u32 {
    if live || (continuous && backend == GpuBackend::Dx12) {
        2
    } else {
        1
    }
}

pub(crate) fn live_resize_policy_change(
    current_present_mode: wgpu::PresentMode,
    current_frame_latency: u32,
    live_present_mode: wgpu::PresentMode,
    frame_latency: u32,
) -> Option<(wgpu::PresentMode, u32)> {
    let present_mode = live_present_mode;
    if present_mode == current_present_mode && frame_latency == current_frame_latency {
        None
    } else {
        Some((present_mode, frame_latency))
    }
}

pub(crate) fn preferred_live_present_mode(modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    [
        wgpu::PresentMode::Mailbox,
        wgpu::PresentMode::Immediate,
        wgpu::PresentMode::AutoVsync,
    ]
    .into_iter()
    .find(|mode| modes.contains(mode))
    .unwrap_or(wgpu::PresentMode::AutoVsync)
}

fn preferred_fifo_present_mode(modes: &[wgpu::PresentMode]) -> wgpu::PresentMode {
    if modes.contains(&wgpu::PresentMode::Fifo) {
        wgpu::PresentMode::Fifo
    } else {
        modes.first().copied().unwrap_or(wgpu::PresentMode::Fifo)
    }
}

fn advertised_transparent_alpha(modes: &[wgpu::CompositeAlphaMode]) -> bool {
    modes.iter().any(|mode| {
        matches!(
            *mode,
            wgpu::CompositeAlphaMode::PreMultiplied
                | wgpu::CompositeAlphaMode::PostMultiplied
                | wgpu::CompositeAlphaMode::Auto
        )
    })
}

pub(crate) fn alpha_mode_needs_surface_recreate(
    want_transparent: bool,
    advertised: &[wgpu::CompositeAlphaMode],
    already_attempted: bool,
) -> bool {
    want_transparent && !already_attempted && !advertised_transparent_alpha(advertised)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface_profile::resolve_surface_profile_internal;

    #[test]
    fn shared_device_enables_only_supported_compression_and_requested_features() {
        use wgpu::Features as F;
        let optional = OPTIONAL_SHARED_DEVICE_FEATURES;
        for available in [
            F::empty(),
            F::TEXTURE_COMPRESSION_BC,
            F::TEXTURE_COMPRESSION_ASTC,
            F::TEXTURE_STORAGE_RASTERIZER_ORDER,
            F::SHADER_F16,
            F::SUBGROUP,
            F::TEXTURE_BINDING_ARRAY,
            F::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING,
            F::PIPELINE_CACHE,
            optional,
        ] {
            assert_eq!(
                shared_device_features_with_disabled(available, F::empty(), F::empty()),
                available
            );
            assert_eq!(
                shared_device_features_with_disabled(
                    available | F::TIMESTAMP_QUERY,
                    F::TIMESTAMP_QUERY,
                    F::empty(),
                ),
                available | F::TIMESTAMP_QUERY,
            );
        }
        assert_eq!(
            shared_device_features_with_disabled(F::TIMESTAMP_QUERY, F::empty(), F::empty()),
            F::empty()
        );
    }

    #[test]
    fn env_ablation_override_masks_individual_and_all_advanced_features() {
        use wgpu::Features as F;
        let all_optional = OPTIONAL_SHARED_DEVICE_FEATURES;

        let disabled = parse_disabled_wgpu_features("rov, f16, unknown-token");
        assert_eq!(
            disabled,
            F::TEXTURE_STORAGE_RASTERIZER_ORDER | F::SHADER_F16
        );
        let enabled = shared_device_features_with_disabled(all_optional, F::empty(), disabled);
        assert!(!enabled.contains(F::TEXTURE_STORAGE_RASTERIZER_ORDER));
        assert!(!enabled.contains(F::SHADER_F16));
        assert!(enabled.contains(F::SUBGROUP));
        assert!(enabled.contains(F::TEXTURE_BINDING_ARRAY));
        assert!(enabled.contains(F::DUAL_SOURCE_BLENDING));

        let bindless_off = parse_disabled_wgpu_features("SUBGROUP;bindless");
        assert_eq!(
            bindless_off,
            F::SUBGROUP
                | F::TEXTURE_BINDING_ARRAY
                | F::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        );

        let all_off = parse_disabled_wgpu_features("all");
        let after_all = shared_device_features_with_disabled(all_optional, F::empty(), all_off);
        assert_eq!(
            after_all,
            F::DUAL_SOURCE_BLENDING
                | F::TEXTURE_COMPRESSION_BC
                | F::TEXTURE_COMPRESSION_ASTC
                | F::PIPELINE_CACHE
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
            resolve_surface_profile_internal(SurfacePresentationPolicy::Sdr, &caps, false)
                .unwrap()
                .color_space,
            C::Srgb
        );
        assert_eq!(
            resolve_surface_profile_internal(SurfacePresentationPolicy::WideGamut, &caps, false)
                .unwrap()
                .color_space,
            C::DisplayP3
        );
        assert_eq!(
            resolve_surface_profile_internal(SurfacePresentationPolicy::Hdr, &caps, false)
                .unwrap()
                .color_space,
            C::ExtendedSrgb
        );
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn dx12_uses_the_dxc_shipped_beside_the_executable() {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let seq = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nana-dxc-{}-{seq}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("app.exe");
        assert!(matches!(
            dx12_shader_compiler(None, Some(&exe)),
            wgpu::Dx12Compiler::Fxc
        ));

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

        let dll = dir.join("dxcompiler.dll");
        std::fs::write(&dll, b"").unwrap();
        match dx12_shader_compiler(None, Some(&exe)) {
            wgpu::Dx12Compiler::DynamicDxc { dxc_path } => {
                assert_eq!(std::path::Path::new(&dxc_path), dll);
            }
            other => panic!("expected the shipped DXC, got {other:?}"),
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn continuous_dx12_and_live_resize_queue_one_more_frame() {
        use nana_gpu::GpuBackend::{Dx12, Metal, Vulkan};
        for backend in [Dx12, Vulkan, Metal] {
            assert_eq!(steady_frame_latency(false, false, backend), 1);
            assert_eq!(steady_frame_latency(true, false, backend), 2);
        }
        assert_eq!(steady_frame_latency(false, true, Dx12), 2);
        assert_eq!(steady_frame_latency(false, true, Vulkan), 1);
        assert_eq!(steady_frame_latency(false, true, Metal), 1);
    }

    #[test]
    fn an_opaque_only_surface_is_rebuilt_for_alpha_at_most_once() {
        use wgpu::CompositeAlphaMode::{Auto, Opaque, PostMultiplied, PreMultiplied};
        assert!(alpha_mode_needs_surface_recreate(true, &[Opaque], false));
        assert!(alpha_mode_needs_surface_recreate(true, &[], false));
        assert!(!alpha_mode_needs_surface_recreate(true, &[Opaque], true));
        assert!(!alpha_mode_needs_surface_recreate(false, &[Opaque], false));
        for offered in [PreMultiplied, PostMultiplied, Auto] {
            assert!(!alpha_mode_needs_surface_recreate(
                true,
                &[Opaque, offered],
                false
            ));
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
            preferred_live_present_mode(&[wgpu::PresentMode::Fifo, wgpu::PresentMode::Immediate]),
            wgpu::PresentMode::Immediate
        );
        assert_eq!(
            preferred_live_present_mode(&[wgpu::PresentMode::AutoVsync]),
            wgpu::PresentMode::AutoVsync
        );
    }

    #[test]
    fn live_resize_policy_reconfigures_once_per_session_and_back() {
        use wgpu::PresentMode;
        assert_eq!(
            live_resize_policy_change(PresentMode::AutoVsync, 1, PresentMode::Mailbox, 2),
            Some((PresentMode::Mailbox, 2))
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 2, PresentMode::Mailbox, 2),
            None
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 2, PresentMode::Mailbox, 1),
            Some((PresentMode::Mailbox, 1))
        );
        assert_eq!(
            live_resize_policy_change(PresentMode::Mailbox, 1, PresentMode::Mailbox, 1),
            None
        );
    }

    #[test]
    fn shared_device_limits_and_memory_hints_stay_bounded() {
        let mut high_adapter = wgpu::Limits::default();
        high_adapter.max_non_sampler_bindings = 1_000_000;
        assert_eq!(
            shared_device_limits(&high_adapter, false).max_non_sampler_bindings,
            16_384
        );
        assert_eq!(
            shared_device_limits(&high_adapter, true).max_non_sampler_bindings,
            1_000_000
        );

        let mut low_adapter = wgpu::Limits::default();
        low_adapter.max_non_sampler_bindings = 8_192;
        assert_eq!(
            shared_device_limits(&low_adapter, false).max_non_sampler_bindings,
            8_192
        );

        match shared_device_memory_hints() {
            wgpu::MemoryHints::Manual {
                suballocated_device_memory_block_size,
            } => {
                assert_eq!(suballocated_device_memory_block_size, (4 << 20)..(8 << 20));
            }
            other => panic!("expected Manual memory hints, got {other:?}"),
        }
    }
}
