//! Settings model re-exports.
//!
//! Leaf chrome (`SettingsRow`, `SettingsCard`) is implemented in Runtime.

#[cfg(feature = "hosted")]
pub use nana_ui_host_desktop::{hosted_window_material_modes, window_material_effect};
pub use nana_ui_shell::settings_model::{
    AppearanceEvent, AppearancePreference, AppearanceSettings, AppearanceSettingsStoreExt,
    BackdropTarget, SettingsError, SettingsModel, SettingsState, SettingsTab, SettingsTabId,
    WindowMaterialMode,
};
