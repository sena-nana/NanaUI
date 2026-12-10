use raw_window_handle::HasWindowHandle;

use crate::platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FallbackColor {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl FallbackColor {
    pub const fn rgba(red: u8, green: u8, blue: u8, alpha: u8) -> Self {
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) const fn tuple(self) -> window_vibrancy::Color {
        (self.red, self.green, self.blue, self.alpha)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialEffect {
    Solid,
    Transparent,
    Vibrancy,
    Mica,
    Acrylic,
}

impl MaterialEffect {
    /// A stable name for logs. What a person reads is the application's to
    /// word.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Solid => "solid",
            Self::Transparent => "transparent",
            Self::Vibrancy => "vibrancy",
            Self::Mica => "mica",
            Self::Acrylic => "acrylic",
        }
    }

    pub const fn wants_transparent_surface(self) -> bool {
        !matches!(self, Self::Solid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialFallback {
    PlatformDoesNotProvideNativeMaterial,
    NativeMaterialUnavailable,
}

impl MaterialFallback {
    /// A stable name for logs.
    pub const fn code(self) -> &'static str {
        match self {
            Self::PlatformDoesNotProvideNativeMaterial => "platform-has-no-native-material",
            Self::NativeMaterialUnavailable => "native-material-unavailable",
        }
    }
}

/// Platform-level native material capability, without requiring a window handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlatformMaterialSupport {
    /// macOS: Vibrancy / UnderWindowBackground.
    Vibrancy,
    /// Windows: Mica and Acrylic APIs exist; the caller must request one.
    MicaAcrylic,
    /// No native material API is invoked.
    None,
}

/// Returns the compile-time material capability of the current target OS.
pub const fn platform_material_support() -> PlatformMaterialSupport {
    if cfg!(target_os = "macos") {
        PlatformMaterialSupport::Vibrancy
    } else if cfg!(target_os = "windows") {
        PlatformMaterialSupport::MicaAcrylic
    } else {
        PlatformMaterialSupport::None
    }
}

/// Hosted Scene GPU material capability.
///
/// macOS Vibrancy is a constant no-op on this path: CAMetalLayer covers the
/// AppKit visual-effect view, so [`apply_hosted_system_material`] always reports
/// [`MaterialFallback::NativeMaterialUnavailable`]. Settings UI should hide
/// Vibrancy when this returns [`PlatformMaterialSupport::None`].
pub const fn hosted_platform_material_support() -> PlatformMaterialSupport {
    if cfg!(target_os = "macos") {
        PlatformMaterialSupport::None
    } else {
        platform_material_support()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaterialOutcome {
    pub effect: MaterialEffect,
    pub fallback: Option<MaterialFallback>,
}

impl MaterialOutcome {
    pub const fn native(effect: MaterialEffect) -> Self {
        Self {
            effect,
            fallback: None,
        }
    }

    pub const fn solid(fallback: MaterialFallback) -> Self {
        Self {
            effect: MaterialEffect::Solid,
            fallback: Some(fallback),
        }
    }

    pub const fn transparent() -> Self {
        Self {
            effect: MaterialEffect::Transparent,
            fallback: None,
        }
    }

    /// User explicitly chose an opaque window background.
    pub const fn chosen_solid() -> Self {
        Self {
            effect: MaterialEffect::Solid,
            fallback: None,
        }
    }

    pub const fn is_native(self) -> bool {
        matches!(
            self.effect,
            MaterialEffect::Vibrancy | MaterialEffect::Mica | MaterialEffect::Acrylic
        )
    }

    pub const fn wants_transparent_surface(self) -> bool {
        self.effect.wants_transparent_surface()
    }

    /// What the window ended up with, for an application to put into words.
    pub const fn status(self) -> MaterialStatus {
        match (self.fallback, self.effect) {
            (Some(reason), applied) => MaterialStatus::FellBack { applied, reason },
            (None, MaterialEffect::Solid) => MaterialStatus::Solid,
            (None, MaterialEffect::Transparent) => MaterialStatus::Transparent,
            (None, effect) => MaterialStatus::Native(effect),
        }
    }
}

/// What a window's material request came to: the three ways it can have been
/// honoured, or what was applied instead and why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaterialStatus {
    /// A system material is showing.
    Native(MaterialEffect),
    /// A transparent window with no system material.
    Transparent,
    /// A solid background, as asked.
    Solid,
    /// The request could not be honoured.
    FellBack {
        applied: MaterialEffect,
        reason: MaterialFallback,
    },
}

pub fn apply_system_material<W: HasWindowHandle + ?Sized>(
    window: &W,
    requested: MaterialEffect,
    appearance: Appearance,
    fallback: FallbackColor,
) -> MaterialOutcome {
    platform::apply(window, requested, appearance, fallback)
}

/// Applies the requested effect on a host-owned GPU surface.
///
/// Scene GPU's CAMetalLayer covers AppKit visual-effect views, so a hosted macOS
/// Vibrancy request reports [`MaterialFallback::NativeMaterialUnavailable`].
pub fn apply_hosted_system_material<W: HasWindowHandle + ?Sized>(
    window: &W,
    requested: MaterialEffect,
    appearance: Appearance,
    fallback: FallbackColor,
) -> MaterialOutcome {
    #[cfg(target_os = "macos")]
    {
        match requested {
            MaterialEffect::Vibrancy => {
                platform::clear(window);
                MaterialOutcome::solid(MaterialFallback::NativeMaterialUnavailable)
            }
            MaterialEffect::Mica | MaterialEffect::Acrylic => {
                platform::clear(window);
                MaterialOutcome::solid(MaterialFallback::PlatformDoesNotProvideNativeMaterial)
            }
            _ => platform::apply(window, requested, appearance, fallback),
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        platform::apply(window, requested, appearance, fallback)
    }
}

pub fn clear_system_material<W: HasWindowHandle + ?Sized>(window: &W) {
    platform::clear(window);
}

#[cfg(test)]
mod tests {
    use super::{
        MaterialEffect, MaterialFallback, MaterialOutcome, hosted_platform_material_support,
        platform_material_support,
    };

    #[test]
    fn transparent_is_an_explicit_non_native_outcome() {
        let outcome = MaterialOutcome::transparent();

        assert_eq!(outcome.effect, MaterialEffect::Transparent);
        assert_eq!(outcome.fallback, None);
        assert!(!outcome.is_native());
    }

    #[test]
    fn a_transparent_outcome_is_not_reported_solid() {
        assert_eq!(
            MaterialOutcome::transparent().status(),
            super::MaterialStatus::Transparent
        );
        assert_eq!(
            MaterialOutcome::chosen_solid().status(),
            super::MaterialStatus::Solid
        );
    }

    #[test]
    fn only_platform_materials_are_native() {
        assert!(!MaterialOutcome::solid(MaterialFallback::NativeMaterialUnavailable).is_native());
        assert!(MaterialOutcome::native(MaterialEffect::Acrylic).is_native());
    }

    #[test]
    fn transparent_surface_is_explicit_and_not_native_blur() {
        assert!(MaterialOutcome::transparent().wants_transparent_surface());
        assert!(!MaterialOutcome::transparent().is_native());
        assert!(!MaterialOutcome::chosen_solid().wants_transparent_surface());
    }

    #[test]
    fn hosted_macos_hides_vibrancy_capability() {
        let hosted = hosted_platform_material_support();
        if cfg!(target_os = "macos") {
            assert_eq!(hosted, super::PlatformMaterialSupport::None);
        } else {
            assert_eq!(hosted, platform_material_support());
        }
    }
}
