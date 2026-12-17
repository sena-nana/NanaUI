//! Settings model re-exports.
//!
//! Leaf chrome (`SettingsRow`, `SettingsCard`) is implemented in Runtime.

pub use nana_ui_core::AppearanceEvent;
pub use nana_ui_core::settings::{
    AppearancePreference, AppearanceSettings, BackdropTarget, WindowMaterialMode,
};
#[cfg(feature = "hosted")]
pub use nana_ui_host_desktop::{hosted_window_material_modes, window_material_effect};
pub use nana_ui_platform::AppearanceSettingsStoreExt;
pub use nana_ui_shell::settings_model::{
    SettingsError, SettingsModel, SettingsState, SettingsTab, SettingsTabId,
};
