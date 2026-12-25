//! Pure Early Splash descriptor, outcome, and work-accounting contracts.

use crate::material::FallbackColor;

/// Largest encoded logo accepted, matching the packager's `early-splash` pack
/// limit: the logo is read before anything else of the application is.
pub const MAX_LOGO_ENCODED_BYTES: usize = 1024 * 1024;
/// Longest logo edge, in pixels.
pub const MAX_LOGO_EDGE: u32 = 1024;
/// Largest logo once decoded to 32-bit pixels.
pub const MAX_LOGO_DECODED_BYTES: usize = 4 * 1024 * 1024;

/// The logo's PNG. Nothing is fetched, scanned or resolved to show it beyond
/// the one source named here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SplashLogo {
    source: SplashLogoSource,
}

/// Where a logo's bytes come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashLogoSource {
    /// Compiled into the binary.
    Embedded(&'static [u8]),
    /// A `nana://res/` URL into the package's `early-splash` pack. The host
    /// reads it once, before the window is shown, from the one pack the
    /// package manifest pins for it; see `docs/reference/startup.md`.
    Packaged(&'static str),
}

impl SplashLogo {
    /// A PNG compiled into the binary.
    pub const fn png(bytes: &'static [u8]) -> Self {
        Self {
            source: SplashLogoSource::Embedded(bytes),
        }
    }

    /// A PNG in the package's `early-splash` pack, named by its
    /// `nana://res/` URL. Needs `nana-ui`'s `packaged-resources` feature and
    /// `NanaApplicationBuilder::resource_packs`; without them the splash
    /// fails with [`SplashPackageError::Unsupported`] or
    /// [`SplashPackageError::NotMounted`] and the application starts anyway.
    pub const fn packaged(url: &'static str) -> Self {
        Self {
            source: SplashLogoSource::Packaged(url),
        }
    }

    pub const fn source(self) -> SplashLogoSource {
        self.source
    }
}

/// Pixel size read from a logo's PNG header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogoInfo {
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplashLogoError {
    TooLarge { bytes: usize },
    NotPng,
    ZeroSize,
    EdgeTooLong { width: u32, height: u32 },
    DecodedTooLarge { bytes: usize },
    Decode(String),
}

impl std::fmt::Display for SplashLogoError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TooLarge { bytes } => write!(
                f,
                "logo is {bytes} bytes; the limit is {MAX_LOGO_ENCODED_BYTES}"
            ),
            Self::NotPng => f.write_str("logo is not a PNG"),
            Self::ZeroSize => f.write_str("logo has no pixels"),
            Self::EdgeTooLong { width, height } => write!(
                f,
                "logo is {width}x{height}; the longest edge allowed is {MAX_LOGO_EDGE}"
            ),
            Self::DecodedTooLarge { bytes } => write!(
                f,
                "logo decodes to {bytes} bytes; the limit is {MAX_LOGO_DECODED_BYTES}"
            ),
            Self::Decode(reason) => write!(f, "logo could not be decoded: {reason}"),
        }
    }
}

impl std::error::Error for SplashLogoError {}

/// What fills the window behind the logo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplashBackground {
    /// The colour the host's default theme uses for the current system
    /// appearance, so the first real frame does not change the backdrop.
    #[default]
    System,
    Color(FallbackColor),
    /// Only the logo is drawn. Meant for transparent windows; an opaque window
    /// shows whatever the platform has under it.
    Transparent,
}

/// A preset the compositor runs on its own. None of them calls back into the
/// application, and none is advanced by a timer in this process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplashAnimation {
    /// A static logo.
    None,
    /// Fades the logo in once, then holds it.
    #[default]
    FadeIn,
    /// Breathes the logo's opacity until handoff.
    Pulse,
    /// Spins the logo until handoff.
    Rotate,
}

impl SplashAnimation {
    pub const fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::FadeIn => "fade-in",
            Self::Pulse => "pulse",
            Self::Rotate => "rotate",
        }
    }
}

/// The whole of what an application can say about its Early Splash.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SplashSpec {
    pub logo: SplashLogo,
    /// Logical client size of the independent splash window and its logo box.
    /// The logo keeps its aspect ratio inside this size.
    pub logo_size: (f32, f32),
    pub background: SplashBackground,
    pub animation: SplashAnimation,
}

impl SplashSpec {
    pub const fn new(logo: SplashLogo) -> Self {
        Self {
            logo,
            logo_size: (128.0, 128.0),
            background: SplashBackground::System,
            animation: SplashAnimation::FadeIn,
        }
    }

    pub const fn with_logo_size(mut self, width: f32, height: f32) -> Self {
        self.logo_size = (width, height);
        self
    }

    pub const fn with_background(mut self, background: SplashBackground) -> Self {
        self.background = background;
        self
    }

    pub const fn with_animation(mut self, animation: SplashAnimation) -> Self {
        self.animation = animation;
        self
    }

    /// Splash client size clamped to something a native window can show.
    pub fn clamped_logo_size(&self) -> (f64, f64) {
        let clamp = |value: f32| {
            if value.is_finite() {
                f64::from(value).clamp(1.0, 4096.0)
            } else {
                128.0
            }
        };
        (clamp(self.logo_size.0), clamp(self.logo_size.1))
    }
}

/// Why a requested animation is not running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashStaticReason {
    /// The user asked the system to reduce motion.
    ReducedMotion,
    /// The compositor refused the animation; the logo is shown still.
    NativeAnimationFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashAnimationOutcome {
    /// The preset is running in the platform compositor.
    Applied(SplashAnimation),
    /// The logo is shown still.
    Static {
        requested: SplashAnimation,
        reason: Option<SplashStaticReason>,
    },
}

/// Why no splash was created. Nothing was allocated for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplashSkip {
    NotConfigured,
    /// The window starts hidden (for example a tray start); a splash would
    /// force it on screen.
    HiddenStart,
    /// An embedding host owns the event loop and the device.
    Embedded,
    /// This platform has no native splash path.
    PlatformUnsupported,
    /// The UI was ready before the splash's rendering resources were: there
    /// was nothing left for it to cover.
    UiReadyFirst,
}

impl SplashSkip {
    pub const fn label(self) -> &'static str {
        match self {
            Self::NotConfigured => "not configured",
            Self::HiddenStart => "window starts hidden",
            Self::Embedded => "embedded host",
            Self::PlatformUnsupported => "platform has no native splash",
            Self::UiReadyFirst => "the UI was ready first",
        }
    }
}

/// Why a configured splash could not be shown. The application starts anyway.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplashFailure {
    Logo(SplashLogoError),
    /// A [`SplashLogo::packaged`] logo could not be read.
    Package(SplashPackageError),
    Native(String),
}

impl std::fmt::Display for SplashFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Logo(error) => error.fmt(f),
            Self::Package(error) => write!(f, "packaged logo unavailable: {error}"),
            Self::Native(reason) => write!(f, "native splash failed: {reason}"),
        }
    }
}

/// Why a packaged logo could not be read. Nothing but the one pack the
/// manifest pins for the URL was opened, and nothing unverified was used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplashPackageError {
    /// This build reads no packages (`nana-ui` without `packaged-resources`).
    Unsupported,
    /// No package is mounted: `resource_packs` was not configured, or the
    /// package manifest is missing or invalid (its own fault says which).
    NotMounted,
    /// Not a `nana://res/` URL of a logical package path.
    InvalidUrl,
    /// No pack claims the path, or its pack holds no such entry.
    NotFound,
    /// The path belongs to a pack of another class, which was not opened:
    /// only `early-splash` packs are read before the runtime exists.
    NotEarlySplash { pack: String, class: &'static str },
    /// The pack could not be opened or the entry failed verification.
    /// `code` is `nana_package::PackError::code`.
    Pack {
        pack: String,
        code: u64,
        reason: String,
    },
    /// The development layout's loose resource directory could not be read.
    Io(String),
}

impl SplashPackageError {
    /// Stable code for diagnostics.
    pub const fn code(&self) -> u64 {
        match self {
            Self::Unsupported => 1,
            Self::NotMounted => 2,
            Self::InvalidUrl => 3,
            Self::NotFound => 4,
            Self::NotEarlySplash { .. } => 5,
            Self::Pack { .. } => 6,
            Self::Io(_) => 7,
        }
    }
}

impl std::fmt::Display for SplashPackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("this build reads no packages"),
            Self::NotMounted => f.write_str("no package is mounted"),
            Self::InvalidUrl => f.write_str("not a nana://res/ URL"),
            Self::NotFound => f.write_str("no early-splash pack holds it"),
            Self::NotEarlySplash { pack, class } => write!(
                f,
                "it belongs to pack `{pack}` of class {class}, not an early-splash pack"
            ),
            Self::Pack { pack, code, reason } => {
                write!(f, "pack `{pack}`: {reason} (code {code})")
            }
            Self::Io(reason) => write!(f, "cannot read it: {reason}"),
        }
    }
}

/// What the platform actually did with a splash request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SplashOutcome {
    Shown { animation: SplashAnimationOutcome },
    Skipped(SplashSkip),
    Failed(SplashFailure),
}

impl SplashOutcome {
    pub const fn is_shown(&self) -> bool {
        matches!(self, Self::Shown { .. })
    }

    /// Stable code for diagnostics: 0 shown and animated, 1 shown static,
    /// 2 skipped, 3 failed.
    pub const fn code(&self) -> u64 {
        match self {
            Self::Shown {
                animation: SplashAnimationOutcome::Applied(_),
            } => 0,
            Self::Shown { .. } => 1,
            Self::Skipped(_) => 2,
            Self::Failed(_) => 3,
        }
    }
}

/// Work a splash has done, for the structural gates: none of it may grow with
/// the number of animation frames, and all of it is released at handoff.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SplashWork {
    /// Times the logo was decoded.
    pub logo_decodes: usize,
    /// Times decoded logo pixels were handed to the compositor.
    pub logo_uploads: usize,
    /// Animations handed to the compositor. One per preset, however long it runs.
    pub animation_submissions: usize,
    /// Compositor transactions this splash published.
    pub commits: usize,
    /// Native objects (layers, visuals, surfaces, devices, hooks) still alive.
    pub live_resources: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splash_spec_clamps_non_finite_and_out_of_range_sizes() {
        let logo = SplashLogo::png(&[]);
        assert_eq!(
            SplashSpec::new(logo)
                .with_logo_size(0.0, 9999.0)
                .clamped_logo_size(),
            (1.0, 4096.0)
        );
        assert_eq!(
            SplashSpec::new(logo)
                .with_logo_size(f32::NAN, f32::INFINITY)
                .clamped_logo_size(),
            (128.0, 128.0)
        );
    }

    #[test]
    fn splash_outcome_codes_match_contract() {
        assert_eq!(
            SplashOutcome::Shown {
                animation: SplashAnimationOutcome::Applied(SplashAnimation::FadeIn)
            }
            .code(),
            0
        );
        assert_eq!(
            SplashOutcome::Shown {
                animation: SplashAnimationOutcome::Static {
                    requested: SplashAnimation::Rotate,
                    reason: Some(SplashStaticReason::ReducedMotion),
                }
            }
            .code(),
            1
        );
        assert_eq!(SplashOutcome::Skipped(SplashSkip::NotConfigured).code(), 2);
        assert_eq!(
            SplashOutcome::Failed(SplashFailure::Native("err".into())).code(),
            3
        );
    }
}
