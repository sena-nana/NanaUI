//! Desktop presentation policy and `NativeChromePolicy` helpers extending
//! [`nana_ui_renderer::ResolvedWindowPresentation`].

use std::sync::Arc;

use nana_ui_platform::{MaterialEffect, MaterialOutcome, WindowDescriptor};
pub(crate) use nana_ui_renderer::__framework::{
    CompositionAvailability, ResolvedSurfaceTarget, SurfaceHandoff, SurfaceHandoffAction,
    demote_unpresentable, resolve_presentation_with_shadow, resolve_window_surface_target,
    window_surface_request,
};
use nana_ui_renderer::ResolvedWindowPresentation;
use nana_window::NonClientRenderingStrategy;

/// Native non-client chrome a client-chrome window must be given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeChromePolicy {
    pub rounded_corners: bool,
    pub suppress_non_client: bool,
    pub non_client_strategy: NonClientRenderingStrategy,
}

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

    pub const fn for_material(
        effective: MaterialEffect,
        strategy: NonClientRenderingStrategy,
    ) -> Self {
        match effective {
            MaterialEffect::Transparent => Self::transparent(strategy),
            MaterialEffect::Solid
            | MaterialEffect::Vibrancy
            | MaterialEffect::Mica
            | MaterialEffect::Acrylic => Self::OPAQUE,
        }
    }
}

/// Desktop extension methods reading [`NativeChromePolicy`] on
/// [`ResolvedWindowPresentation`].
pub trait DesktopWindowPresentationExt {
    fn chrome(&self) -> Option<NativeChromePolicy>;
}

impl DesktopWindowPresentationExt for ResolvedWindowPresentation {
    fn chrome(&self) -> Option<NativeChromePolicy> {
        self.chrome_policy()
            .and_then(|any| any.downcast_ref::<NativeChromePolicy>().copied())
    }
}

pub(crate) fn resolve_window_presentation(
    settings: &WindowDescriptor,
    requested: MaterialEffect,
    applied: MaterialOutcome,
    alpha_mode: wgpu::CompositeAlphaMode,
    backend: wgpu::Backend,
    target: ResolvedSurfaceTarget,
    non_client: NonClientRenderingStrategy,
) -> ResolvedWindowPresentation {
    let effective = demote_unpresentable(applied, alpha_mode, backend);
    let shadow = crate::window_shadow::pending(crate::window_shadow::intent(
        settings,
        effective.effect == MaterialEffect::Transparent,
    ));
    let chrome = (!settings.system_caption)
        .then(|| NativeChromePolicy::for_material(effective.effect, non_client));
    resolve_presentation_with_shadow(
        requested,
        effective,
        alpha_mode,
        backend,
        target,
        shadow,
        chrome.map(|policy| Arc::new(policy) as Arc<dyn std::any::Any + Send + Sync>),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use nana_ui_platform::{MaterialFallback, WindowSurfacePreference};
    use nana_ui_renderer::__framework::{
        PLATFORM_HAS_COMPOSITION_TARGET, presentation_resolved_target,
    };
    use nana_ui_renderer::{GpuBackendPolicy, SurfaceTargetFallback, WindowSurfaceTarget};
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
            let mut resolved = resolve_window_presentation(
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
        let resolved = resolve_window_presentation(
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
        let resolved = resolve_window_presentation(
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
            let resolved = resolve_window_presentation(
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
        let resolved = resolve_window_presentation(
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
        let resolved = resolve_window_presentation(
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
        let strip = NativeChromePolicy::transparent(NonClientRenderingStrategy::StripFrameStyles);
        assert!(strip.suppress_non_client);
        assert!(strip.frameless());
        assert!(!strip.rounded_corners);
        assert!(strip.non_client_rendering_enabled());

        let suppress =
            NativeChromePolicy::transparent(NonClientRenderingStrategy::SuppressNonClientRendering);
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
            let resolved = resolve_window_presentation(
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
        assert_eq!(explicit.resolved, WindowSurfaceTarget::NativeWindow);
        // Elsewhere there is no composition target to ask for, so none to
        // fall back from.
        assert_eq!(
            explicit.fallback,
            PLATFORM_HAS_COMPOSITION_TARGET.then_some(SurfaceTargetFallback::BackendUnavailable)
        );
    }

    /// A window that could not be composed reports the plain path it is really
    /// on, the target it asked for, and why — so a program can see the
    /// difference instead of inferring it from the material.
    #[test]
    fn a_window_that_could_not_be_composed_reports_the_target_it_lost() {
        for reason in [
            SurfaceTargetFallback::BackendUnavailable,
            SurfaceTargetFallback::TargetUnavailable,
        ] {
            let resolved = resolve_window_presentation(
                &settings(),
                MaterialEffect::Transparent,
                MaterialOutcome::transparent(),
                Opaque,
                Dx12,
                ResolvedSurfaceTarget::fell_back(WindowSurfaceTarget::Composition, reason, false),
                NonClientRenderingStrategy::StripFrameStyles,
            );
            assert_eq!(
                resolved.requested_target(),
                WindowSurfaceTarget::Composition
            );
            assert_eq!(resolved.surface_target(), WindowSurfaceTarget::NativeWindow);
            assert_eq!(resolved.target_fallback(), Some(reason));
            // The plain DX12 path cannot present the transparency either, and
            // that is a separate, separately reported outcome.
            assert_eq!(resolved.effective().effect, MaterialEffect::Solid);
            assert_eq!(resolved.chrome(), Some(NativeChromePolicy::OPAQUE));
            // A later reconcile carries the same target verdict forward.
            assert_eq!(
                presentation_resolved_target(&resolved).fallback,
                Some(reason)
            );
        }
    }

    /// The host owns no part of a system-caption window's frame, whatever it
    /// presents.
    #[test]
    fn a_system_caption_window_has_no_host_chrome_policy() {
        let settings = WindowDescriptor::new("caption").system_caption(true);
        for (applied, alpha) in [
            (MaterialOutcome::transparent(), PreMultiplied),
            (MaterialOutcome::chosen_solid(), Opaque),
        ] {
            let resolved = resolve_window_presentation(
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
