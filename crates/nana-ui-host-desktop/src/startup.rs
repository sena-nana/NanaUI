//! Two-phase startup (Issue #225): GPU options + forwarding to `nana-ui-headless`.

use std::sync::Arc;

pub(crate) use nana_ui_headless::startup::StartupRequest;
pub use nana_ui_headless::startup::{
    LogoInfo, MAX_LOGO_DECODED_BYTES, MAX_LOGO_EDGE, MAX_LOGO_ENCODED_BYTES, SplashAnimation,
    SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo, SplashLogoError,
    SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec,
    SplashStaticReason, SplashWork, StartupError, StartupHandle, StartupPhase, StartupStatus,
    StartupTakeover, StartupTicket, StartupTimeline, StartupWork,
};
use nana_ui_platform::SharedStore;
use nana_ui_renderer::{GpuAdapterChoice, GpuPowerPreference, PipelineCacheStore};
pub use nana_window::validate_logo;

/// What an application asks of its startup, before anything else of it runs.
#[derive(Clone, Default)]
pub struct StartupOptions {
    pub splash: Option<SplashSpec>,
    /// The GPU adapter the shared device is created on, at startup and again
    /// when it is replaced after a device loss.
    pub adapter: GpuAdapterChoice,
    /// Preferred GPU power tier for automatic adapter selection.
    pub power_preference: GpuPowerPreference,
    /// Where the device's shader and pipeline cache lives between runs.
    pub pipeline_cache: Option<Arc<dyn PipelineCacheStore>>,
    /// The host's persistent store.
    pub store: Option<SharedStore>,
}

impl std::fmt::Debug for StartupOptions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("StartupOptions")
            .field("splash", &self.splash)
            .field("adapter", &self.adapter)
            .field("power_preference", &self.power_preference)
            .field("pipeline_cache", &self.pipeline_cache.is_some())
            .field("store", &self.store.is_some())
            .finish()
    }
}

/// Stores compare by identity.
impl PartialEq for StartupOptions {
    fn eq(&self, other: &Self) -> bool {
        self.splash == other.splash
            && self.adapter == other.adapter
            && self.power_preference == other.power_preference
            && match (&self.pipeline_cache, &other.pipeline_cache) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
    }
}

impl StartupOptions {
    pub const fn with_splash(mut self, splash: SplashSpec) -> Self {
        self.splash = Some(splash);
        self
    }

    pub fn with_store(mut self, store: SharedStore) -> Self {
        self.store = Some(store);
        self
    }

    pub fn with_adapter(mut self, adapter: GpuAdapterChoice) -> Self {
        self.adapter = adapter;
        self
    }

    pub const fn with_power_preference(mut self, preference: GpuPowerPreference) -> Self {
        self.power_preference = preference;
        self
    }

    pub fn with_pipeline_cache(mut self, store: Arc<dyn PipelineCacheStore>) -> Self {
        self.pipeline_cache = Some(store);
        self
    }
}
