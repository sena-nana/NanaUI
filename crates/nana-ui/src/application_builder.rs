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
            #[cfg(feature = "hosted")]
            single_instance: None,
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
    #[cfg(feature = "hosted")]
    single_instance: Option<InstanceDirectory>,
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

    /// Run once per data directory: when [`Self::run`] finds another
    /// instance on the same [`ApplicationPaths::data`], it hands this
    /// process's command line to it
    /// ([`nana_ui_host_desktop::RuntimeProgram::launch_requested`]) and
    /// returns `Ok` without creating a window or the program.
    ///
    /// Read and write files under the data directory from the program, not
    /// before `run`: until then this may still be the second instance.
    #[cfg(feature = "hosted")]
    pub fn single_instance(mut self) -> Self {
        self.single_instance = Some(InstanceDirectory::Data);
        self
    }

    /// [`Self::single_instance`] for an application that keeps its files
    /// somewhere other than [`ApplicationPaths::data`]: one instance per
    /// `directory`.
    #[cfg(feature = "hosted")]
    pub fn single_instance_in(mut self, directory: impl Into<std::path::PathBuf>) -> Self {
        self.single_instance = Some(InstanceDirectory::At(directory.into()));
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
        self.run_hosted::<Program>(settings, None)
    }

    /// [`Self::run`] with a host-injected persistent store.
    #[cfg(feature = "hosted")]
    pub fn run_with_store<Program: nana_ui_host_desktop::RuntimeProgram>(
        self,
        settings: nana_ui_host_desktop::WindowDescriptor,
        store: nana_ui_platform::SharedStore,
    ) -> Result<(), nana_ui_host_desktop::HostedRunError> {
        self.run_hosted::<Program>(settings, Some(store))
    }

    #[cfg(feature = "hosted")]
    fn run_hosted<Program: nana_ui_host_desktop::RuntimeProgram>(
        mut self,
        settings: nana_ui_host_desktop::WindowDescriptor,
        store: Option<nana_ui_platform::SharedStore>,
    ) -> Result<(), nana_ui_host_desktop::HostedRunError> {
        // Before diagnostics: their files are the running instance's too.
        let (instance, refused) = match self.claim_instance()? {
            Claim::Run(instance) => (instance, None),
            Claim::Refused(reason) => (None, Some(reason)),
            Claim::Forwarded => return Ok(()),
        };
        let startup = nana_ui_host_desktop::StartupOptions {
            splash: self.splash,
            pipeline_cache: self.pipeline_cache.clone(),
            store,
            launches: instance.as_ref().map(nana_window::SingleInstance::inbox),
            ..Default::default()
        };
        let session = self.start();
        if let Some(reason) = refused {
            nana_diagnostics::fault!(
                nana_diagnostics::framework::host::SINGLE_INSTANCE_UNAVAILABLE;
                "{reason}"
            );
        }
        let result = nana_ui_host_desktop::run_runtime_with::<Program>(settings, startup);
        record_run_result(&result);
        drop(session);
        // Last: the next instance may start once this one wrote everything.
        drop(instance);
        result
    }

    /// Never keeps the application from running because the system has no
    /// means for it; only an instance that is there and does not answer does.
    #[cfg(feature = "hosted")]
    fn claim_instance(&mut self) -> Result<Claim, nana_ui_host_desktop::HostedRunError> {
        use nana_window::{InstanceClaim, LaunchRequest, SingleInstance, SingleInstanceError};

        // The packager's self-check opens no window and must report on this
        // binary, whatever else runs.
        #[cfg(feature = "packaged-resources")]
        if std::env::var_os(nana_package::SELF_CHECK_ENV).is_some() {
            return Ok(Claim::Run(None));
        }
        let directory = match self.single_instance.take() {
            None => return Ok(Claim::Run(None)),
            Some(InstanceDirectory::At(directory)) => directory,
            Some(InstanceDirectory::Data) => {
                // `start` reports the error if the paths do not resolve.
                if self.paths.is_none() {
                    self.paths = ApplicationPaths::resolve(&self.identity).ok();
                }
                match published_application_paths().or(self.paths.as_ref()) {
                    Some(paths) => paths.data().to_path_buf(),
                    None => return Ok(Claim::Run(None)),
                }
            }
        };
        match SingleInstance::claim(&directory, &LaunchRequest::current()) {
            Ok(InstanceClaim::Primary(instance)) => Ok(Claim::Run(Some(instance))),
            Ok(InstanceClaim::Forwarded) => Ok(Claim::Forwarded),
            Err(error @ SingleInstanceError::Unresponsive) => Err(
                nana_ui_host_desktop::HostedRunError::Startup(error.to_string()),
            ),
            Err(SingleInstanceError::Unsupported) => Ok(Claim::Run(None)),
            Err(SingleInstanceError::System(reason)) => Ok(Claim::Refused(reason)),
        }
    }
}

/// The directory a single instance has to itself.
#[cfg(feature = "hosted")]
enum InstanceDirectory {
    Data,
    At(std::path::PathBuf),
}

#[cfg(feature = "hosted")]
enum Claim {
    Run(Option<nana_window::SingleInstance>),
    /// Run, although the system could not say whether another instance does.
    Refused(String),
    Forwarded,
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
