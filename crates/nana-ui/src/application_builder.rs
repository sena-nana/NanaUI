//! Process-level application setup: identity, [`ApplicationPaths`], and
//! diagnostics (Issues #226 / #227).
//!
//! ```ignore
//! NanaApplication::builder(ApplicationIdentity::new("dev.nana.live", "NanaLive", "1.0"))
//!     .diagnostics(DiagnosticsConfig::default())
//!     .run::<RuntimeApplication<App>>(WindowDescriptor::new("NanaLive"))
//! ```
//!
//! Diagnostics are opt-in: without `.diagnostics(..)` nothing is recorded and
//! every framework call site costs one relaxed atomic load.

use nana_diagnostics::{
    Diagnostics, DiagnosticsConfig, DiagnosticsGuard, DiagnosticsPaths, SessionMetadata,
};
use nana_ui_platform::{
    ApplicationIdentity, ApplicationPaths, publish_application_paths, published_application_paths,
};

/// Entry point for process-level setup.
pub struct NanaApplication;

impl NanaApplication {
    pub fn builder(identity: ApplicationIdentity) -> NanaApplicationBuilder {
        NanaApplicationBuilder {
            identity,
            paths: None,
            diagnostics: DiagnosticsConfig::disabled(),
            #[cfg(feature = "packaged-resources")]
            resource_packs: None,
            #[cfg(feature = "hosted")]
            splash: None,
            #[cfg(feature = "hosted")]
            pipeline_cache: None,
        }
    }

    /// The paths published by the first builder started in this process.
    pub fn paths() -> Option<&'static ApplicationPaths> {
        published_application_paths()
    }

    /// The process's diagnostics runtime, if one is installed.
    pub fn diagnostics() -> Option<Diagnostics> {
        nana_diagnostics::global()
    }

    /// The package manifest this application was started with (packaged
    /// builds that enabled [`NanaApplicationBuilder::resource_packs`]).
    #[cfg(feature = "packaged-resources")]
    pub fn package_manifest() -> Option<&'static nana_package::manifest::PackageManifest> {
        nana_ui_renderer::packaged_resources::package_manifest()
    }
}

#[must_use]
pub struct NanaApplicationBuilder {
    identity: ApplicationIdentity,
    paths: Option<ApplicationPaths>,
    diagnostics: DiagnosticsConfig,
    #[cfg(feature = "packaged-resources")]
    resource_packs: Option<nana_ui_renderer::ResourcePackOptions>,
    #[cfg(feature = "hosted")]
    splash: Option<nana_ui_host_desktop::SplashSpec>,
    #[cfg(feature = "hosted")]
    pipeline_cache: Option<std::sync::Arc<dyn nana_ui_renderer::PipelineCacheStore>>,
}

/// Keeps process-level services alive. Dropping it shuts diagnostics down
/// with a final durable flush, so bind it for the life of the app.
#[must_use = "dropping the session shuts diagnostics down immediately"]
pub struct ApplicationSession {
    paths: Option<&'static ApplicationPaths>,
    diagnostics: Option<DiagnosticsGuard>,
}

impl ApplicationSession {
    /// `None` when the platform directories could not be resolved (e.g. no
    /// `HOME` in a container); the application still runs.
    pub fn paths(&self) -> Option<&'static ApplicationPaths> {
        self.paths
    }

    /// `None` when diagnostics are disabled or another instance was already
    /// installed in this process.
    pub fn diagnostics(&self) -> Option<&Diagnostics> {
        self.diagnostics.as_ref().map(DiagnosticsGuard::diagnostics)
    }
}

impl NanaApplicationBuilder {
    /// Use these paths instead of resolving them for the running process.
    /// Paths are published once per process: if an earlier builder already
    /// published some, those stay in effect.
    pub fn paths(mut self, paths: ApplicationPaths) -> Self {
        self.paths = Some(paths);
        self
    }

    pub fn diagnostics(mut self, config: DiagnosticsConfig) -> Self {
        self.diagnostics = config;
        self
    }

    /// Show `splash` on the primary window before the GPU device and the
    /// program exist; see [`crate::startup`].
    #[cfg(feature = "hosted")]
    pub fn early_splash(mut self, splash: nana_ui_host_desktop::SplashSpec) -> Self {
        self.splash = Some(splash);
        self
    }

    /// Keep the GPU device's shader and pipeline cache in `store` between
    /// runs: a warm start then skips most shader compilation. Where the bytes
    /// live is the application's choice (typically its cache directory, one
    /// file per [`crate::PipelineCacheKey::file_stem`]).
    #[cfg(feature = "hosted")]
    pub fn pipeline_cache(
        mut self,
        store: std::sync::Arc<dyn nana_ui_renderer::PipelineCacheStore>,
    ) -> Self {
        self.pipeline_cache = Some(store);
        self
    }

    /// Mount the package's resource packs behind `nana://res/` at
    /// [`Self::start`]: the package manifest is read (and its signature
    /// checked as `options` demands) and each pack opens on its first
    /// lookup. Starting with `NANA_PACKAGE_VALIDATE=1` turns startup into
    /// the packager's self-check (`docs/reference/packaging.md`).
    #[cfg(feature = "packaged-resources")]
    pub fn resource_packs(mut self, options: nana_ui_renderer::ResourcePackOptions) -> Self {
        self.resource_packs = Some(options);
        self
    }

    /// Resolve and publish the paths and start diagnostics. For hosts that
    /// run their own loop (embedded); [`Self::run`] calls this.
    ///
    /// Never fails the application: when the platform directories cannot be
    /// resolved it logs to stderr, the session has no paths, and diagnostics
    /// stay in memory.
    pub fn start(self) -> ApplicationSession {
        #[cfg(feature = "packaged-resources")]
        let splash_logo = self.packaged_splash_logo();
        let resolved = match self.paths {
            Some(paths) => Ok(paths),
            None => ApplicationPaths::resolve(&self.identity),
        };
        let paths = match resolved {
            Ok(paths) => Some(publish_application_paths(paths)),
            Err(error) => {
                eprintln!(
                    "NanaUI: cannot resolve application paths: {error}; running without them"
                );
                None
            }
        };
        let diagnostics = if self.diagnostics.enabled {
            install_diagnostics(&self.identity, self.diagnostics, paths)
        } else {
            None
        };
        #[cfg(feature = "packaged-resources")]
        {
            #[cfg(feature = "hosted")]
            let exit_code = nana_ui_renderer::packaged_resources::start_with_splash_validator(
                &self.identity,
                paths,
                self.resource_packs.as_ref(),
                splash_logo,
                Some(&nana_ui_host_desktop::validate_logo),
            );
            #[cfg(not(feature = "hosted"))]
            let exit_code = nana_ui_renderer::packaged_resources::start(
                &self.identity,
                paths,
                self.resource_packs.as_ref(),
                splash_logo,
            );
            if let Some(code) = exit_code {
                // Self-check: flush diagnostics (faults recorded while mounting)
                // and exit before any window, device or program exists.
                drop(diagnostics);
                std::process::exit(code);
            }
        }
        ApplicationSession { paths, diagnostics }
    }

    /// The `nana://res/` URL of a packaged Early Splash logo, for the
    /// package self-check.
    #[cfg(feature = "packaged-resources")]
    fn packaged_splash_logo(&self) -> Option<&'static str> {
        #[cfg(feature = "hosted")]
        if let Some(nana_ui_host_desktop::SplashLogoSource::Packaged(url)) =
            self.splash.map(|splash| splash.logo.source())
        {
            return Some(url);
        }
        None
    }

    /// Start process services, run the Scene host, then shut down cleanly.
    #[cfg(feature = "hosted")]
    pub fn run<Program: nana_ui_host_desktop::RuntimeProgram>(
        self,
        settings: nana_ui_host_desktop::WindowDescriptor,
    ) -> Result<(), nana_ui_host_desktop::HostedRunError> {
        let startup = nana_ui_host_desktop::StartupOptions {
            splash: self.splash,
            pipeline_cache: self.pipeline_cache.clone(),
            ..Default::default()
        };
        let session = self.start();
        let result = nana_ui_host_desktop::run_runtime_with::<Program>(settings, startup);
        record_run_result(&result);
        drop(session);
        result
    }

    /// [`Self::run`] with a host-injected persistent store.
    #[cfg(feature = "hosted")]
    pub fn run_with_store<Program: nana_ui_host_desktop::RuntimeProgram>(
        self,
        settings: nana_ui_host_desktop::WindowDescriptor,
        store: nana_ui_platform::SharedStore,
    ) -> Result<(), nana_ui_host_desktop::HostedRunError> {
        let startup = nana_ui_host_desktop::StartupOptions {
            splash: self.splash,
            pipeline_cache: self.pipeline_cache.clone(),
            ..Default::default()
        };
        let session = self.start();
        let result =
            nana_ui_host_desktop::run_runtime_with::<Program>(settings, startup.with_store(store));
        record_run_result(&result);
        drop(session);
        result
    }
}

fn install_diagnostics(
    identity: &ApplicationIdentity,
    config: DiagnosticsConfig,
    paths: Option<&ApplicationPaths>,
) -> Option<DiagnosticsGuard> {
    let layout = paths.map_or("unresolved", |p| p.layout().as_str());
    let mut meta = SessionMetadata::new(&identity.id, &identity.name, &identity.version)
        .framework_version(env!("CARGO_PKG_VERSION"))
        .extra("layout", layout);
    if let Some(build_id) = &identity.build_id {
        meta = meta.build_id(build_id);
    }
    if let Some(vendor) = &identity.vendor {
        meta = meta.extra("vendor", vendor);
    }
    let files = paths.map_or_else(DiagnosticsPaths::in_memory, |p| {
        DiagnosticsPaths::new(p.logs(), p.crash())
    });
    // A second builder in one process keeps the first runtime.
    let guard = nana_diagnostics::install(config, meta, files).ok();
    // `start` runs on the thread that will drive the event loop: register
    // it now so its first frame does not pay for ring allocation.
    nana_diagnostics::register_thread();
    guard
}

#[cfg(feature = "hosted")]
fn record_run_result(result: &Result<(), nana_ui_host_desktop::HostedRunError>) {
    if let Err(error) = result {
        nana_diagnostics::fault!(
            nana_diagnostics::framework::host::RUN_FAILED;
            "{error}"
        );
    }
}
