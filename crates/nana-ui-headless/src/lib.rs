//! Headless retained runtime host, document wrapper, text measurement, and
//! backend-neutral window/program contracts for NanaUI.

pub mod document_access;
pub mod driver;
pub mod headless;
pub mod nana_text;
pub mod program;
pub mod runtime_animation;
pub mod runtime_document;
pub mod startup;
pub mod tasks;
pub mod text_engine;
pub mod window_registry;
pub mod window_service;

pub use document_access::DocumentAccessError;
pub use driver::{MAX_PROGRAM_DISPATCHES, ProgramDriver};
pub use headless::{
    HeadlessColorSampler, HeadlessFileDialog, HeadlessOptions, HeadlessQuiesce, HeadlessReport,
    HeadlessRuntime, HeadlessTurn, HeadlessWindow, headless_geometry,
};
pub use nana_text::{
    HostFontError, HostFontRegistration, HostFontScope, HostFontStyle, NanaTextShaper,
    ResolvedFontFace, alias_host_font_face_local, register_host_font_bytes,
    register_host_font_face, register_host_font_face_source, register_host_font_face_styled,
    register_host_font_file, register_host_font_source, register_host_font_source_file,
    resolve_font_faces, set_sans_serif_family, shaped_face_families, unregister_host_font,
};
pub use program::{
    FrameDemand, GpuBackendPolicy, HeadlessProgram, HeadlessProgramContext, HostDocumentAccess,
    HostFailure, ReportHostFailure, RoutedInput, RuntimeProgramUpdate, RuntimeRedraw,
    RuntimeTaskError, SurfaceAlphaMode, SurfaceTargetFallback, WindowContextTag,
    WindowPresentationSummary, WindowSurfaceTarget, capture_input, event_window,
};
pub use runtime_animation::RuntimeAnimationClock;
pub use runtime_document::{RuntimeDocument, RuntimeFrameUpdate};
pub use startup::{
    SplashAnimation, SplashAnimationOutcome, SplashBackground, SplashFailure, SplashLogo,
    SplashLogoError, SplashLogoSource, SplashOutcome, SplashPackageError, SplashSkip, SplashSpec,
    SplashStaticReason, SplashWork, StartupError, StartupHandle, StartupPhase, StartupStatus,
    StartupTakeover, StartupTicket, StartupTimeline, StartupWork,
};
pub use tasks::{
    TASK_QUEUE_CAPACITY, TASK_WORKERS, TaskPool, spawn_detached_task_workers, spawn_task_workers,
};
#[cfg(feature = "bundled-fonts")]
pub use text_engine::use_hermetic_fonts;
pub use window_registry::WindowRegistry;
pub use window_service::{
    SurfacePresentMode, WindowCapture, WindowCursor, WindowDescriptor, WindowEffects, WindowError,
    WindowHandle, WindowInteraction, WindowLevel, WindowRequest, WindowService,
    WindowSurfacePreference,
};
