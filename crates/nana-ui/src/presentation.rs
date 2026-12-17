//! Resolved per-window presentation.

use nana_ui_platform::{FullscreenMode, MaterialEffect, MaterialFallback, MaterialOutcome};
#[cfg(feature = "hosted")]
use nana_ui_platform::{WindowDescriptor, WindowSurfacePreference};
#[cfg(feature = "hosted")]
use nana_window::NonClientRenderingStrategy;
use std::time::{Duration, Instant};

pub use nana_ui_headless::program::{
    GpuBackendPolicy, SurfaceAlphaMode, SurfaceTargetFallback, WindowPresentationSummary,
    WindowSurfaceTarget,
};

#[cfg(feature = "hosted")]
pub(crate) const SURFACE_HANDOFF_OVERLAP: Duration = Duration::from_millis(100);

/// Decision reached by [`SurfaceHandoff::plan`] when a live window transitions
/// between transparent and opaque surfaces.
#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SurfaceHandoffAction {
    ApplyNow,
    StageOpaque,
    DeferOpaqueInFullscreen,
}

/// Host-owned state machine coordinating flicker-free transitions between
/// transparent and opaque native window surfaces.
#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum SurfaceHandoff {
    #[default]
    Settled,
    StagingOpaque {
        presented_at: Option<Instant>,
    },
    DeferredOpaque,
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
impl SurfaceHandoff {
    pub(crate) const fn paints_opaque_clear(self) -> bool {
        matches!(self, Self::StagingOpaque { .. } | Self::DeferredOpaque)
    }

    pub(crate) fn plan(
        &mut self,
        currently_transparent: bool,
        wants_transparent: bool,
        presented: bool,
        fullscreen: Option<FullscreenMode>,
    ) -> SurfaceHandoffAction {
        self.plan_for(
            currently_transparent,
            wants_transparent,
            presented,
            fullscreen,
            cfg!(target_os = "macos"),
        )
    }

    pub(crate) fn plan_for(
        &mut self,
        currently_transparent: bool,
        wants_transparent: bool,
        presented: bool,
        fullscreen: Option<FullscreenMode>,
        is_macos: bool,
    ) -> SurfaceHandoffAction {
        if wants_transparent || !currently_transparent || !presented {
            *self = Self::Settled;
            return SurfaceHandoffAction::ApplyNow;
        }
        if is_macos && fullscreen == Some(FullscreenMode::Borderless) {
            *self = Self::DeferredOpaque;
            return SurfaceHandoffAction::DeferOpaqueInFullscreen;
        }
        if !matches!(self, Self::StagingOpaque { .. }) {
            *self = Self::StagingOpaque { presented_at: None };
        }
        SurfaceHandoffAction::StageOpaque
    }

    pub(crate) fn note_frame_presented(&mut self, now: Instant) -> bool {
        if let Self::StagingOpaque { presented_at } = self
            && presented_at.is_none()
        {
            *presented_at = Some(now);
            return true;
        }
        false
    }

    pub(crate) fn commit_deadline(self) -> Option<Instant> {
        match self {
            Self::StagingOpaque {
                presented_at: Some(at),
            } => Some(at + Duration::from_millis(100)),
            _ => None,
        }
    }

    pub(crate) fn ready_to_commit(self, now: Instant) -> bool {
        self.commit_deadline()
            .is_some_and(|deadline| now >= deadline)
    }

    pub(crate) fn finish(&mut self) {
        *self = Self::Settled;
    }
}

pub(crate) const fn surface_alpha_mode_from_wgpu(
    mode: wgpu::CompositeAlphaMode,
) -> SurfaceAlphaMode {
    match mode {
        wgpu::CompositeAlphaMode::Auto => SurfaceAlphaMode::Auto,
        wgpu::CompositeAlphaMode::Opaque => SurfaceAlphaMode::Opaque,
        wgpu::CompositeAlphaMode::PreMultiplied => SurfaceAlphaMode::PreMultiplied,
        wgpu::CompositeAlphaMode::PostMultiplied => SurfaceAlphaMode::PostMultiplied,
        wgpu::CompositeAlphaMode::Inherit => SurfaceAlphaMode::Inherit,
    }
}

/// Whether this process can present a window through a platform compositor.
#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CompositionAvailability {
    Available,
    Unavailable,
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
impl CompositionAvailability {
    const fn available(self) -> bool {
        matches!(self, Self::Available)
    }

    pub(crate) fn for_backend(policy: GpuBackendPolicy, backend: wgpu::Backend) -> Self {
        let composable = cfg!(target_os = "windows") && backend == wgpu::Backend::Dx12;
        if policy.wants_composition() && composable {
            Self::Available
        } else {
            Self::Unavailable
        }
    }
}

/// Native non-client chrome a client-chrome window must be given.
#[cfg(feature = "hosted")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeChromePolicy {
    pub rounded_corners: bool,
    pub suppress_non_client: bool,
    pub non_client_strategy: NonClientRenderingStrategy,
}

#[cfg(feature = "hosted")]
impl NativeChromePolicy {
    pub const OPAQUE: Self = Self {
        rounded_corners: true,
        suppress_non_client: false,
        non_client_strategy: NonClientRenderingStrategy::StripFrameStyles,
    };

    pub const fn transparent(strategy: NonClientRenderingStrategy) -> Self {
        Self {
            rounded_corners: false,
            suppress_non_client: true,
            non_client_strategy: strategy,
        }
    }

    pub const fn frameless(self) -> bool {
        self.suppress_non_client && self.non_client_strategy.strips_frame_styles()
    }

    pub const fn non_client_rendering_enabled(self) -> bool {
        !(self.suppress_non_client && !self.non_client_strategy.strips_frame_styles())
    }

    const fn for_material(effective: MaterialEffect, strategy: NonClientRenderingStrategy) -> Self {
        match effective {
            MaterialEffect::Transparent => Self::transparent(strategy),
            MaterialEffect::Solid
            | MaterialEffect::Vibrancy
            | MaterialEffect::Mica
            | MaterialEffect::Acrylic => Self::OPAQUE,
        }
    }
}

/// What one window presents, and the native chrome that presentation requires.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedWindowPresentation {
    summary: WindowPresentationSummary,
    #[cfg(feature = "hosted")]
    chrome: Option<NativeChromePolicy>,
}

impl ResolvedWindowPresentation {
    #[cfg(feature = "hosted")]
    pub(crate) fn resolve(
        settings: &WindowDescriptor,
        requested: MaterialEffect,
        applied: MaterialOutcome,
        alpha_mode: wgpu::CompositeAlphaMode,
        backend: wgpu::Backend,
        target: ResolvedSurfaceTarget,
        non_client: NonClientRenderingStrategy,
    ) -> Self {
        let effective = demote_unpresentable(applied, alpha_mode, backend);
        let shadow = crate::window_shadow::pending(crate::window_shadow::intent(
            settings,
            effective.effect == MaterialEffect::Transparent,
        ));
        let summary = WindowPresentationSummary::new(
            requested,
            effective,
            surface_alpha_mode_from_wgpu(alpha_mode),
            target.requested,
            target.resolved,
            target.fallback,
            shadow,
        );
        Self {
            summary,
            chrome: (!settings.system_caption)
                .then(|| NativeChromePolicy::for_material(effective.effect, non_client)),
        }
    }

    pub(crate) const fn closed() -> Self {
        Self {
            summary: WindowPresentationSummary::closed(),
            #[cfg(feature = "hosted")]
            chrome: None,
        }
    }

    pub(crate) const fn summary(self) -> WindowPresentationSummary {
        self.summary
    }

    pub const fn shadow(&self) -> nana_ui_platform::WindowShadowOutcome {
        self.summary.shadow()
    }

    #[cfg_attr(not(feature = "hosted"), allow(dead_code))]
    pub(crate) fn record_shadow(&mut self, outcome: nana_ui_platform::WindowShadowOutcome) {
        self.summary.record_shadow(outcome);
    }

    pub const fn requested(&self) -> MaterialEffect {
        self.summary.requested()
    }

    pub const fn effective(&self) -> MaterialOutcome {
        self.summary.effective()
    }

    pub const fn alpha_mode(&self) -> SurfaceAlphaMode {
        self.summary.alpha_mode()
    }

    pub const fn surface_target(&self) -> WindowSurfaceTarget {
        self.summary.surface_target()
    }

    pub const fn requested_target(&self) -> WindowSurfaceTarget {
        self.summary.requested_target()
    }

    pub const fn target_fallback(&self) -> Option<SurfaceTargetFallback> {
        self.summary.target_fallback()
    }

    #[cfg_attr(not(feature = "hosted"), allow(dead_code))]
    pub(crate) const fn resolved_target(&self) -> ResolvedSurfaceTarget {
        ResolvedSurfaceTarget {
            requested: self.summary.requested_target(),
            resolved: self.summary.surface_target(),
            fallback: self.summary.target_fallback(),
            required: false,
        }
    }

    #[cfg(feature = "hosted")]
    pub const fn chrome(&self) -> Option<NativeChromePolicy> {
        self.chrome
    }

    #[cfg_attr(not(feature = "hosted"), allow(dead_code))]
    pub(crate) fn needs_material_reset(&self) -> bool {
        self.summary.needs_material_reset()
    }
}

#[cfg(feature = "hosted")]
const PLATFORM_HAS_COMPOSITION_TARGET: bool = cfg!(target_os = "windows");

#[cfg(feature = "hosted")]
pub(crate) fn window_surface_request(
    preference: WindowSurfacePreference,
    policy: GpuBackendPolicy,
) -> WindowSurfaceTarget {
    if !PLATFORM_HAS_COMPOSITION_TARGET {
        return WindowSurfaceTarget::NativeWindow;
    }
    match preference {
        WindowSurfacePreference::NativeWindow => WindowSurfaceTarget::NativeWindow,
        WindowSurfacePreference::Composition | WindowSurfacePreference::RequireComposition => {
            WindowSurfaceTarget::Composition
        }
        WindowSurfacePreference::Auto if policy.wants_composition() => {
            WindowSurfaceTarget::Composition
        }
        WindowSurfacePreference::Auto => WindowSurfaceTarget::NativeWindow,
    }
}

#[cfg(feature = "hosted")]
pub(crate) fn resolve_window_surface_target(
    requested: WindowSurfaceTarget,
    required: bool,
    availability: CompositionAvailability,
) -> ResolvedSurfaceTarget {
    if requested.composed() && !availability.available() {
        ResolvedSurfaceTarget::fell_back(
            requested,
            SurfaceTargetFallback::BackendUnavailable,
            required,
        )
    } else {
        ResolvedSurfaceTarget::honoured(requested, required)
    }
}

/// A presentation target after every fallback step, with the request it came
/// from so the outcome stays observable.
#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ResolvedSurfaceTarget {
    pub(crate) requested: WindowSurfaceTarget,
    pub(crate) resolved: WindowSurfaceTarget,
    pub(crate) fallback: Option<SurfaceTargetFallback>,
    pub(crate) required: bool,
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
impl ResolvedSurfaceTarget {
    pub(crate) const fn honoured(target: WindowSurfaceTarget, required: bool) -> Self {
        Self {
            requested: target,
            resolved: target,
            fallback: None,
            required,
        }
    }

    pub(crate) const fn fell_back(
        requested: WindowSurfaceTarget,
        fallback: SurfaceTargetFallback,
        required: bool,
    ) -> Self {
        Self {
            requested,
            resolved: WindowSurfaceTarget::NativeWindow,
            fallback: Some(fallback),
            required,
        }
    }

    pub(crate) const fn forbidden_fallback(self) -> Option<SurfaceTargetFallback> {
        match self.fallback {
            Some(fallback) if self.required => Some(fallback),
            _ => None,
        }
    }
}

#[cfg_attr(not(feature = "hosted"), allow(dead_code))]
fn demote_unpresentable(
    applied: MaterialOutcome,
    alpha_mode: wgpu::CompositeAlphaMode,
    backend: wgpu::Backend,
) -> MaterialOutcome {
    if applied.wants_transparent_surface()
        && alpha_mode == wgpu::CompositeAlphaMode::Opaque
        && backend != wgpu::Backend::Gl
    {
        return MaterialOutcome::solid(MaterialFallback::NativeMaterialUnavailable);
    }
    applied
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "hosted")]
    mod hosted_tests {
        use super::*;
        use wgpu::Backend::{Dx12, Gl, Vulkan};
        use wgpu::CompositeAlphaMode::{Opaque, PreMultiplied};

        fn settings() -> WindowDescriptor {
            WindowDescriptor::new("presentation")
        }

        #[test]
        fn a_resolved_shadow_is_pending_until_the_host_records_what_it_applied() {
            use nana_ui_platform::{WindowShadow, WindowShadowBackend, WindowShadowFallback};
            for request in [
                WindowShadow::Auto,
                WindowShadow::None,
                WindowShadow::Custom(Default::default()),
            ] {
                let mut resolved = ResolvedWindowPresentation::resolve(
                    &settings().shadow(request),
                    MaterialEffect::Solid,
                    MaterialOutcome::chosen_solid(),
                    Opaque,
                    Vulkan,
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                    NonClientRenderingStrategy::StripFrameStyles,
                );
                assert_eq!(resolved.shadow().backend, WindowShadowBackend::None);
                assert_eq!(
                    resolved.shadow().fallback,
                    Some(WindowShadowFallback::Pending)
                );
                resolved.record_shadow(nana_ui_platform::WindowShadowOutcome::disabled());
                assert_eq!(
                    resolved.shadow(),
                    nana_ui_platform::WindowShadowOutcome::disabled()
                );
            }
        }

        #[test]
        fn a_demoted_transparent_request_carries_opaque_chrome() {
            let resolved = ResolvedWindowPresentation::resolve(
                &settings(),
                MaterialEffect::Transparent,
                MaterialOutcome::transparent(),
                Opaque,
                Dx12,
                ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                NonClientRenderingStrategy::StripFrameStyles,
            );

            assert_eq!(resolved.requested(), MaterialEffect::Transparent);
            assert_eq!(resolved.effective().effect, MaterialEffect::Solid);
            assert_eq!(
                resolved.effective().fallback,
                Some(MaterialFallback::NativeMaterialUnavailable)
            );
            assert_eq!(resolved.chrome(), Some(NativeChromePolicy::OPAQUE));
            assert!(resolved.needs_material_reset());
        }

        #[test]
        fn a_presentable_transparent_request_keeps_transparent_chrome() {
            let resolved = ResolvedWindowPresentation::resolve(
                &settings(),
                MaterialEffect::Transparent,
                MaterialOutcome::transparent(),
                PreMultiplied,
                Dx12,
                ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::Composition, false),
                NonClientRenderingStrategy::StripFrameStyles,
            );

            assert_eq!(resolved.effective(), MaterialOutcome::transparent());
            assert_eq!(
                resolved.chrome(),
                Some(NativeChromePolicy::transparent(
                    NonClientRenderingStrategy::StripFrameStyles
                ))
            );
            assert!(!resolved.needs_material_reset());
            assert!(resolved.surface_target().composed());
        }

        #[test]
        fn native_materials_keep_the_dwm_frame_they_are_made_of() {
            for effect in [MaterialEffect::Mica, MaterialEffect::Acrylic] {
                let resolved = ResolvedWindowPresentation::resolve(
                    &settings(),
                    effect,
                    MaterialOutcome::native(effect),
                    PreMultiplied,
                    Dx12,
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                    NonClientRenderingStrategy::StripFrameStyles,
                );
                assert_eq!(resolved.effective().effect, effect);
                assert_eq!(resolved.chrome(), Some(NativeChromePolicy::OPAQUE));
            }
        }

        #[test]
        fn a_gles_surface_alpha_mode_is_not_a_verdict() {
            let resolved = ResolvedWindowPresentation::resolve(
                &settings(),
                MaterialEffect::Transparent,
                MaterialOutcome::transparent(),
                Opaque,
                Gl,
                ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                NonClientRenderingStrategy::StripFrameStyles,
            );
            assert_eq!(resolved.effective(), MaterialOutcome::transparent());
            assert_eq!(
                resolved.chrome(),
                Some(NativeChromePolicy::transparent(
                    NonClientRenderingStrategy::StripFrameStyles
                ))
            );
        }

        #[test]
        fn the_plain_path_is_transparent_where_the_surface_negotiates_it() {
            let resolved = ResolvedWindowPresentation::resolve(
                &settings(),
                MaterialEffect::Transparent,
                MaterialOutcome::transparent(),
                PreMultiplied,
                Vulkan,
                ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                NonClientRenderingStrategy::StripFrameStyles,
            );
            assert_eq!(
                resolved.chrome(),
                Some(NativeChromePolicy::transparent(
                    NonClientRenderingStrategy::StripFrameStyles
                ))
            );
        }

        #[test]
        fn a_transparent_client_suppresses_the_non_client_area_either_way() {
            let strip =
                NativeChromePolicy::transparent(NonClientRenderingStrategy::StripFrameStyles);
            assert!(strip.suppress_non_client);
            assert!(strip.frameless());
            assert!(!strip.rounded_corners);
            assert!(strip.non_client_rendering_enabled());

            let suppress = NativeChromePolicy::transparent(
                NonClientRenderingStrategy::SuppressNonClientRendering,
            );
            assert!(suppress.suppress_non_client);
            assert!(!suppress.frameless());
            assert!(!suppress.rounded_corners);
            assert!(!suppress.non_client_rendering_enabled());

            let opaque = NativeChromePolicy::OPAQUE;
            assert!(!opaque.suppress_non_client);
            assert!(!opaque.frameless());
            assert!(opaque.rounded_corners);
            assert!(opaque.non_client_rendering_enabled());

            for strategy in [
                NonClientRenderingStrategy::StripFrameStyles,
                NonClientRenderingStrategy::SuppressNonClientRendering,
            ] {
                let resolved = ResolvedWindowPresentation::resolve(
                    &settings(),
                    MaterialEffect::Transparent,
                    MaterialOutcome::transparent(),
                    PreMultiplied,
                    Dx12,
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::Composition, false),
                    strategy,
                );
                assert_eq!(
                    resolved.chrome().map(|chrome| chrome.non_client_strategy),
                    Some(strategy)
                );
            }
        }

        fn composed_here() -> WindowSurfaceTarget {
            if PLATFORM_HAS_COMPOSITION_TARGET {
                WindowSurfaceTarget::Composition
            } else {
                WindowSurfaceTarget::NativeWindow
            }
        }

        #[test]
        fn one_composition_capable_process_still_gives_each_window_its_own_target() {
            let policy = GpuBackendPolicy::CompositionCapable;
            assert_eq!(
                window_surface_request(WindowSurfacePreference::Auto, policy),
                composed_here()
            );
            assert_eq!(
                window_surface_request(WindowSurfacePreference::Composition, policy),
                composed_here()
            );
            assert_eq!(
                window_surface_request(WindowSurfacePreference::NativeWindow, policy),
                WindowSurfaceTarget::NativeWindow
            );
        }

        #[test]
        fn a_plain_process_keeps_every_window_on_the_native_surface() {
            let policy = GpuBackendPolicy::Plain;
            assert!(!policy.wants_composition());
            assert_eq!(
                window_surface_request(WindowSurfacePreference::Auto, policy),
                WindowSurfaceTarget::NativeWindow
            );
            let explicit = resolve_window_surface_target(
                window_surface_request(WindowSurfacePreference::Composition, policy),
                false,
                CompositionAvailability::Unavailable,
            );
            if PLATFORM_HAS_COMPOSITION_TARGET {
                assert_eq!(
                    explicit,
                    ResolvedSurfaceTarget::fell_back(
                        WindowSurfaceTarget::Composition,
                        SurfaceTargetFallback::BackendUnavailable,
                        false
                    )
                );
            } else {
                assert_eq!(
                    explicit,
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false)
                );
            }
        }

        #[test]
        fn only_a_window_that_requires_the_compositor_refuses_to_open_without_it() {
            let required = WindowSurfaceTarget::Composition;
            let refused = resolve_window_surface_target(
                required,
                WindowSurfacePreference::RequireComposition.requires_composition(),
                CompositionAvailability::Unavailable,
            );
            assert_eq!(
                refused.forbidden_fallback(),
                Some(SurfaceTargetFallback::BackendUnavailable)
            );
            let tolerant = resolve_window_surface_target(
                WindowSurfaceTarget::Composition,
                WindowSurfacePreference::Composition.requires_composition(),
                CompositionAvailability::Unavailable,
            );
            assert_eq!(tolerant.forbidden_fallback(), None);
            assert_eq!(tolerant.resolved, WindowSurfaceTarget::NativeWindow);
            assert_eq!(
                resolve_window_surface_target(required, true, CompositionAvailability::Available)
                    .forbidden_fallback(),
                None
            );
        }

        #[test]
        fn requiring_composition_is_met_by_the_native_window_where_that_is_composited() {
            let policy = GpuBackendPolicy::CompositionCapable;
            let requested =
                window_surface_request(WindowSurfacePreference::RequireComposition, policy);
            let resolved = resolve_window_surface_target(
                requested,
                WindowSurfacePreference::RequireComposition.requires_composition(),
                CompositionAvailability::Unavailable,
            );
            if PLATFORM_HAS_COMPOSITION_TARGET {
                assert_eq!(
                    resolved.forbidden_fallback(),
                    Some(SurfaceTargetFallback::BackendUnavailable)
                );
            } else {
                assert_eq!(requested, WindowSurfaceTarget::NativeWindow);
                assert_eq!(resolved.forbidden_fallback(), None);
                assert_eq!(resolved.resolved, WindowSurfaceTarget::NativeWindow);
            }
        }

        #[test]
        fn availability_follows_the_device_a_recovery_landed_on() {
            let wanted = GpuBackendPolicy::CompositionCapable;
            assert_eq!(
                CompositionAvailability::for_backend(wanted, Dx12),
                if cfg!(target_os = "windows") {
                    CompositionAvailability::Available
                } else {
                    CompositionAvailability::Unavailable
                }
            );
            for backend in [Vulkan, Gl] {
                assert_eq!(
                    CompositionAvailability::for_backend(wanted, backend),
                    CompositionAvailability::Unavailable,
                );
            }
            assert_eq!(
                CompositionAvailability::for_backend(GpuBackendPolicy::Plain, Dx12),
                CompositionAvailability::Unavailable
            );
        }

        #[test]
        fn availability_only_answers_the_windows_that_asked() {
            for availability in [
                CompositionAvailability::Available,
                CompositionAvailability::Unavailable,
            ] {
                assert_eq!(
                    resolve_window_surface_target(
                        WindowSurfaceTarget::NativeWindow,
                        false,
                        availability
                    ),
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false)
                );
            }
            assert_eq!(
                resolve_window_surface_target(
                    WindowSurfaceTarget::Composition,
                    false,
                    CompositionAvailability::Available
                ),
                ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::Composition, false)
            );
        }

        #[test]
        fn a_window_that_could_not_be_composed_reports_the_target_it_lost() {
            for reason in [
                SurfaceTargetFallback::BackendUnavailable,
                SurfaceTargetFallback::TargetUnavailable,
            ] {
                let resolved = ResolvedWindowPresentation::resolve(
                    &settings(),
                    MaterialEffect::Transparent,
                    MaterialOutcome::transparent(),
                    Opaque,
                    Dx12,
                    ResolvedSurfaceTarget::fell_back(
                        WindowSurfaceTarget::Composition,
                        reason,
                        false,
                    ),
                    NonClientRenderingStrategy::StripFrameStyles,
                );
                assert_eq!(
                    resolved.requested_target(),
                    WindowSurfaceTarget::Composition
                );
                assert_eq!(resolved.surface_target(), WindowSurfaceTarget::NativeWindow);
                assert_eq!(resolved.target_fallback(), Some(reason));
                assert_eq!(resolved.effective().effect, MaterialEffect::Solid);
                assert_eq!(resolved.chrome(), Some(NativeChromePolicy::OPAQUE));
                assert_eq!(resolved.resolved_target().fallback, Some(reason));
            }
        }

        #[test]
        fn a_system_caption_window_has_no_host_chrome_policy() {
            let settings = WindowDescriptor::new("caption").system_caption(true);
            for (applied, alpha) in [
                (MaterialOutcome::transparent(), PreMultiplied),
                (MaterialOutcome::chosen_solid(), Opaque),
            ] {
                let resolved = ResolvedWindowPresentation::resolve(
                    &settings,
                    applied.effect,
                    applied,
                    alpha,
                    Dx12,
                    ResolvedSurfaceTarget::honoured(WindowSurfaceTarget::NativeWindow, false),
                    NonClientRenderingStrategy::StripFrameStyles,
                );
                assert_eq!(resolved.chrome(), None);
            }
        }
    }

    #[test]
    fn surface_handoff_stages_opaque_frame_and_commits_after_overlap() {
        let mut handoff = SurfaceHandoff::default();
        let t0 = Instant::now();

        assert_eq!(
            handoff.plan_for(true, false, false, None, false),
            SurfaceHandoffAction::ApplyNow
        );
        assert!(!handoff.paints_opaque_clear());

        assert_eq!(
            handoff.plan_for(true, false, true, None, false),
            SurfaceHandoffAction::StageOpaque
        );
        assert!(handoff.paints_opaque_clear());
        assert_eq!(handoff.commit_deadline(), None);
        assert!(!handoff.ready_to_commit(t0));

        assert!(handoff.note_frame_presented(t0));
        assert!(!handoff.note_frame_presented(t0 + Duration::from_millis(10)));
        assert_eq!(
            handoff.commit_deadline(),
            Some(t0 + Duration::from_millis(100))
        );
        assert!(!handoff.ready_to_commit(t0 + Duration::from_millis(50)));
        assert!(handoff.ready_to_commit(t0 + Duration::from_millis(100)));

        assert_eq!(
            handoff.plan_for(true, false, true, None, false),
            SurfaceHandoffAction::StageOpaque
        );
        assert_eq!(
            handoff.commit_deadline(),
            Some(t0 + Duration::from_millis(100))
        );

        assert_eq!(
            handoff.plan_for(true, true, true, None, false),
            SurfaceHandoffAction::ApplyNow
        );
        assert!(!handoff.paints_opaque_clear());
        assert_eq!(handoff.commit_deadline(), None);
    }

    #[test]
    fn surface_handoff_defers_native_switch_in_macos_space_fullscreen_only() {
        let mut handoff = SurfaceHandoff::default();

        assert_eq!(
            handoff.plan_for(true, false, true, Some(FullscreenMode::Borderless), true),
            SurfaceHandoffAction::DeferOpaqueInFullscreen
        );
        assert!(handoff.paints_opaque_clear());
        assert_eq!(handoff.commit_deadline(), None);

        assert_eq!(
            handoff.plan_for(true, false, true, Some(FullscreenMode::Simple), true),
            SurfaceHandoffAction::StageOpaque
        );
        assert!(handoff.paints_opaque_clear());

        handoff.finish();
        assert_eq!(
            handoff.plan_for(true, false, true, Some(FullscreenMode::Borderless), false),
            SurfaceHandoffAction::StageOpaque
        );
    }
}
