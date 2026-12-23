//! Resolved per-window presentation.

use std::any::Any;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nana_ui_platform::{
    FullscreenMode, MaterialEffect, MaterialFallback, MaterialOutcome, WindowSurfacePreference,
};

pub use nana_ui_headless::program::{
    GpuBackendPolicy, SurfaceAlphaMode, SurfaceTargetFallback, WindowPresentationSummary,
    WindowSurfaceTarget,
};

pub const SURFACE_HANDOFF_OVERLAP: Duration = Duration::from_millis(100);

/// Decision reached by [`SurfaceHandoff::plan`] when a live window transitions
/// between transparent and opaque surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceHandoffAction {
    ApplyNow,
    StageOpaque,
    DeferOpaqueInFullscreen,
}

/// Host-owned state machine coordinating flicker-free transitions between
/// transparent and opaque native window surfaces.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SurfaceHandoff {
    #[default]
    Settled,
    StagingOpaque {
        presented_at: Option<Instant>,
    },
    DeferredOpaque,
}

impl SurfaceHandoff {
    pub const fn paints_opaque_clear(self) -> bool {
        matches!(self, Self::StagingOpaque { .. } | Self::DeferredOpaque)
    }

    pub fn plan(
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

    pub fn plan_for(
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

    pub fn note_frame_presented(&mut self, now: Instant) -> bool {
        if let Self::StagingOpaque { presented_at } = self
            && presented_at.is_none()
        {
            *presented_at = Some(now);
            return true;
        }
        false
    }

    pub fn commit_deadline(self) -> Option<Instant> {
        match self {
            Self::StagingOpaque {
                presented_at: Some(at),
            } => Some(at + Duration::from_millis(100)),
            _ => None,
        }
    }

    pub fn ready_to_commit(self, now: Instant) -> bool {
        self.commit_deadline()
            .is_some_and(|deadline| now >= deadline)
    }

    pub fn finish(&mut self) {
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompositionAvailability {
    Available,
    Unavailable,
}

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

/// What one window presents, plus an optional host-attached desktop chrome policy.
#[derive(Clone)]
pub struct ResolvedWindowPresentation {
    summary: WindowPresentationSummary,
    chrome_policy: Option<Arc<dyn Any + Send + Sync>>,
}

impl fmt::Debug for ResolvedWindowPresentation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResolvedWindowPresentation")
            .field("summary", &self.summary)
            .field("has_chrome_policy", &self.chrome_policy.is_some())
            .finish()
    }
}

impl PartialEq for ResolvedWindowPresentation {
    fn eq(&self, other: &Self) -> bool {
        self.summary == other.summary
            && self.chrome_policy.is_some() == other.chrome_policy.is_some()
    }
}

impl ResolvedWindowPresentation {
    pub(crate) fn resolve_with_shadow(
        requested: MaterialEffect,
        applied: MaterialOutcome,
        alpha_mode: wgpu::CompositeAlphaMode,
        backend: wgpu::Backend,
        target: ResolvedSurfaceTarget,
        shadow: nana_ui_platform::WindowShadowOutcome,
        chrome_policy: Option<Arc<dyn Any + Send + Sync>>,
    ) -> Self {
        let effective = demote_unpresentable(applied, alpha_mode, backend);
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
            chrome_policy,
        }
    }

    pub fn from_summary(summary: WindowPresentationSummary) -> Self {
        Self {
            summary,
            chrome_policy: None,
        }
    }

    pub fn with_chrome_policy(mut self, policy: Option<Arc<dyn Any + Send + Sync>>) -> Self {
        self.chrome_policy = policy;
        self
    }

    pub fn chrome_policy(&self) -> Option<&Arc<dyn Any + Send + Sync>> {
        self.chrome_policy.as_ref()
    }

    pub const fn closed() -> Self {
        Self {
            summary: WindowPresentationSummary::closed(),
            chrome_policy: None,
        }
    }

    pub const fn summary(&self) -> WindowPresentationSummary {
        self.summary
    }

    pub const fn shadow(&self) -> nana_ui_platform::WindowShadowOutcome {
        self.summary.shadow()
    }

    pub fn record_shadow(&mut self, outcome: nana_ui_platform::WindowShadowOutcome) {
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

    pub(crate) const fn resolved_target(&self) -> ResolvedSurfaceTarget {
        ResolvedSurfaceTarget {
            requested: self.summary.requested_target(),
            resolved: self.summary.surface_target(),
            fallback: self.summary.target_fallback(),
            required: false,
        }
    }

    pub fn needs_material_reset(&self) -> bool {
        self.summary.needs_material_reset()
    }
}

pub const PLATFORM_HAS_COMPOSITION_TARGET: bool = cfg!(target_os = "windows");

pub fn window_surface_request(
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

pub fn resolve_window_surface_target(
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedSurfaceTarget {
    pub requested: WindowSurfaceTarget,
    pub resolved: WindowSurfaceTarget,
    pub fallback: Option<SurfaceTargetFallback>,
    pub required: bool,
}

impl ResolvedSurfaceTarget {
    pub const fn honoured(target: WindowSurfaceTarget, required: bool) -> Self {
        Self {
            requested: target,
            resolved: target,
            fallback: None,
            required,
        }
    }

    pub const fn fell_back(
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

    pub const fn forbidden_fallback(self) -> Option<SurfaceTargetFallback> {
        match self.fallback {
            Some(fallback) if self.required => Some(fallback),
            _ => None,
        }
    }
}

pub(crate) fn demote_unpresentable(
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
    use wgpu::Backend::{Dx12, Gl, Vulkan};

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

    /// A window may ask to fail rather than present another way. That is the
    /// only thing that makes an unavailable compositor a startup failure —
    /// every other window falls back and keeps the application alive.
    #[test]
    fn only_a_window_that_requires_the_compositor_refuses_to_open_without_it() {
        // The composition target itself, as Windows asks for it.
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

        // The ordinary composition request takes the fallback instead.
        let tolerant = resolve_window_surface_target(
            WindowSurfaceTarget::Composition,
            WindowSurfacePreference::Composition.requires_composition(),
            CompositionAvailability::Unavailable,
        );
        assert_eq!(tolerant.forbidden_fallback(), None);
        assert_eq!(tolerant.resolved, WindowSurfaceTarget::NativeWindow);

        // And a window that got what it asked for has nothing forbidden.
        assert_eq!(
            resolve_window_surface_target(required, true, CompositionAvailability::Available)
                .forbidden_fallback(),
            None
        );
    }

    /// Off Windows the native window surface is the system compositor's, so a
    /// window that requires composition opens on it rather than refusing —
    /// otherwise such an app could not start on macOS at all.
    #[test]
    fn requiring_composition_is_met_by_the_native_window_where_that_is_composited() {
        let policy = GpuBackendPolicy::CompositionCapable;
        let requested = window_surface_request(WindowSurfacePreference::RequireComposition, policy);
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

    /// A replacement device can land on another backend. Whether the process
    /// can still compose has to follow it, or a window opened after the switch
    /// would be created without a redirection bitmap for a compositor the new
    /// device cannot reach.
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
                "{backend:?} has no composition surface target"
            );
        }
        // A process that never asked for it does not acquire it by recovering
        // onto a backend that could have provided it.
        assert_eq!(
            CompositionAvailability::for_backend(GpuBackendPolicy::Plain, Dx12),
            CompositionAvailability::Unavailable
        );
    }

    /// Availability only constrains a window that asked to be composed. A
    /// window on the native surface is never "fallen back".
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
}
