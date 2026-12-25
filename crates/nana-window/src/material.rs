use raw_window_handle::HasWindowHandle;

pub use nana_ui_platform::{
    FallbackColor, MaterialEffect, MaterialFallback, MaterialOutcome, MaterialStatus,
};

use crate::platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Appearance {
    Dark,
    Light,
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
