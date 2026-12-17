//! Settings, appearance, and workspace tab models for NanaUI shell.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize};

pub use nana_ui_core::material::{
    BackdropTarget, DEFAULT_BACKDROP_OPACITY, MAX_BACKDROP_OPACITY, MIN_BACKDROP_OPACITY,
    clamp_backdrop_opacity,
};
pub use nana_ui_core::theme::{ThemeAppearance, ThemeChoice, ThemeId};
use nana_ui_core::{FrameworkStrings, Icon, ThemeMetrics, UI_METRICS};
use nana_ui_platform::{AppSettings, StoreError};

/// Persisted theme selection owned by an application settings store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemePreference {
    #[serde(default = "default_theme_id")]
    pub theme_id: ThemeId,
}

/// Persisted appearance bundle. Theme identity is stored beside appearance
/// policy so custom themes survive a restart without making `AppearanceSettings`
/// carry application-owned registry state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppearancePreference {
    #[serde(flatten)]
    pub appearance: AppearanceSettings,
    #[serde(default = "default_theme_id")]
    pub theme_id: ThemeId,
}

fn default_theme_id() -> ThemeId {
    ThemeId::new("nana.light")
}

impl Default for ThemePreference {
    fn default() -> Self {
        Self {
            theme_id: default_theme_id(),
        }
    }
}

/// CSS px for the four exposed radius steps (micro / control / card / page).
const DEFAULT_RADIUS_XS: f32 = 2.0;
const DEFAULT_RADIUS_SM: f32 = 6.0;
const DEFAULT_RADIUS_MD: f32 = 10.0;
const DEFAULT_RADIUS_LG: f32 = 14.0;

/// Window backdrop selected by the app or Appearance settings.
///
/// `Translucent` is window alpha only. Vibrancy / Mica / Acrylic must be requested
/// explicitly; hosts must not substitute another blur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WindowMaterialMode {
    #[default]
    Solid,
    Translucent,
    Vibrancy,
    Mica,
    Acrylic,
}

impl WindowMaterialMode {
    /// What the material is called: the framework's words for solid and
    /// translucent, the platform's names for the rest.
    pub fn label(self, strings: &FrameworkStrings) -> &str {
        match self {
            Self::Solid => &strings.material_solid,
            Self::Translucent => &strings.material_translucent,
            Self::Vibrancy => "Vibrancy",
            Self::Mica => "Mica",
            Self::Acrylic => "Acrylic",
        }
    }

    pub const fn wants_native(self) -> bool {
        matches!(self, Self::Vibrancy | Self::Mica | Self::Acrylic)
    }

    pub const fn wants_transparent_surface(self) -> bool {
        !matches!(self, Self::Solid)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AppearanceSettings {
    radius_xs: f32,
    radius_sm: f32,
    radius_md: f32,
    radius_lg: f32,
    workspace_corners_enabled: bool,
    window_material: WindowMaterialMode,
    backdrop_target: BackdropTarget,
    backdrop_opacity: f32,
    titlebar_follows_sidebar: bool,
}

impl AppearanceSettings {
    pub const MIN_STANDARD_RADIUS: u8 = 8;
    pub const MAX_STANDARD_RADIUS: u8 = 28;
    pub const MIN_BACKDROP_OPACITY: f32 = MIN_BACKDROP_OPACITY;
    pub const MAX_BACKDROP_OPACITY: f32 = MAX_BACKDROP_OPACITY;
    /// Default cover opacity when native material is active.
    ///
    /// Matches Lilia's `--lilia-backdrop-opacity` (0.64). Do not silent-regress to older UI mix factors
    /// such as 0.78 (hover blending in widgets, not Appearance).
    pub const DEFAULT_BACKDROP_OPACITY: f32 = DEFAULT_BACKDROP_OPACITY;
    /// Theme restored by [`AppearanceEvent::Reset`], matching Lilia
    /// `resetAppearanceDefaults` (`setTheme("light")`).
    ///
    /// Not [`ThemeAppearance::default`] (Dark): reset always returns to Light.
    pub const RESET_THEME: ThemeAppearance = ThemeAppearance::Light;

    pub fn new(standard_radius: f32) -> Self {
        let radius_md = normalize_radius(standard_radius, DEFAULT_RADIUS_MD);
        Self {
            radius_xs: DEFAULT_RADIUS_XS,
            radius_sm: DEFAULT_RADIUS_SM,
            radius_md,
            radius_lg: DEFAULT_RADIUS_LG,
            workspace_corners_enabled: true,
            window_material: WindowMaterialMode::Solid,
            backdrop_target: BackdropTarget::Sidebar,
            backdrop_opacity: Self::DEFAULT_BACKDROP_OPACITY,
            titlebar_follows_sidebar: true,
        }
    }

    /// Page / "standard" radius (`radius_md`). Kept for persisted hosts.
    pub fn standard_radius(&self) -> f32 {
        self.radius_md
    }

    pub fn radius_xs(&self) -> f32 {
        self.radius_xs
    }

    pub fn radius_sm(&self) -> f32 {
        self.radius_sm
    }

    pub fn radius_md(&self) -> f32 {
        self.radius_md
    }

    pub fn radius_lg(&self) -> f32 {
        self.radius_lg
    }

    pub fn workspace_corners_enabled(&self) -> bool {
        self.workspace_corners_enabled
    }

    pub fn window_material(&self) -> WindowMaterialMode {
        self.window_material
    }

    pub fn backdrop_target(&self) -> BackdropTarget {
        self.backdrop_target
    }

    pub fn backdrop_opacity(&self) -> f32 {
        self.backdrop_opacity
    }

    pub fn titlebar_follows_sidebar(&self) -> bool {
        self.titlebar_follows_sidebar
    }

    pub fn metrics(&self) -> ThemeMetrics {
        ThemeMetrics {
            radius_xs: self.radius_xs,
            radius_sm: self.radius_sm,
            radius_md: self.radius_md,
            radius_lg: self.radius_lg,
            // Not settings of their own: they keep their default distance
            // above `lg`, so raising `lg` cannot leave the rounder steps
            // behind it.
            radius_xl: self.radius_lg + (UI_METRICS.radius_xl - UI_METRICS.radius_lg),
            radius_xxl: self.radius_lg + (UI_METRICS.radius_xxl - UI_METRICS.radius_lg),
            ..UI_METRICS
        }
    }

    pub fn set_standard_radius(&mut self, standard_radius: f32) -> bool {
        self.set_radius_md(standard_radius)
    }

    pub fn set_radius_xs(&mut self, radius: f32) -> bool {
        replace_radius(&mut self.radius_xs, radius, DEFAULT_RADIUS_XS)
    }

    pub fn set_radius_sm(&mut self, radius: f32) -> bool {
        replace_radius(&mut self.radius_sm, radius, DEFAULT_RADIUS_SM)
    }

    pub fn set_radius_md(&mut self, radius: f32) -> bool {
        replace_radius(&mut self.radius_md, radius, DEFAULT_RADIUS_MD)
    }

    pub fn set_radius_lg(&mut self, radius: f32) -> bool {
        replace_radius(&mut self.radius_lg, radius, DEFAULT_RADIUS_LG)
    }

    pub fn set_workspace_corners_enabled(&mut self, enabled: bool) -> bool {
        if self.workspace_corners_enabled == enabled {
            return false;
        }
        self.workspace_corners_enabled = enabled;
        true
    }

    pub fn set_window_material(&mut self, mode: WindowMaterialMode) -> bool {
        if self.window_material == mode {
            return false;
        }
        self.window_material = mode;
        true
    }

    pub fn set_backdrop_target(&mut self, target: BackdropTarget) -> bool {
        if self.backdrop_target == target {
            return false;
        }
        self.backdrop_target = target;
        true
    }

    pub const fn clamp_backdrop_opacity(opacity: f32) -> f32 {
        clamp_backdrop_opacity(opacity)
    }

    pub fn set_backdrop_opacity(&mut self, opacity: f32) -> bool {
        let opacity = Self::clamp_backdrop_opacity(opacity);
        if (self.backdrop_opacity - opacity).abs() < f32::EPSILON {
            return false;
        }
        self.backdrop_opacity = opacity;
        true
    }

    pub fn set_titlebar_follows_sidebar(&mut self, enabled: bool) -> bool {
        if self.titlebar_follows_sidebar == enabled {
            return false;
        }
        self.titlebar_follows_sidebar = enabled;
        true
    }

    pub fn reset(&mut self) -> bool {
        let defaults = Self::default();
        if self == &defaults {
            return false;
        }
        *self = defaults;
        true
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn restore_json(&mut self, value: &str) -> Result<(), serde_json::Error> {
        *self = serde_json::from_str(value)?;
        Ok(())
    }

    pub fn to_json_with_theme_id(&self, theme_id: &ThemeId) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(&AppearancePreference {
            appearance: *self,
            theme_id: theme_id.clone(),
        })
    }

    pub fn restore_json_with_theme_id(
        &mut self,
        value: &str,
    ) -> Result<ThemeId, serde_json::Error> {
        let restored: AppearancePreference = serde_json::from_str(value)?;
        *self = restored.appearance;
        Ok(restored.theme_id)
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self::new(UI_METRICS.radius_md)
    }
}

impl Serialize for AppearanceSettings {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeStruct;
        let mut state = serializer.serialize_struct("AppearanceSettings", 10)?;
        state.serialize_field("radius_xs", &self.radius_xs)?;
        state.serialize_field("radius_sm", &self.radius_sm)?;
        state.serialize_field("radius_md", &self.radius_md)?;
        state.serialize_field("radius_lg", &self.radius_lg)?;
        state.serialize_field("standard_radius", &self.radius_md)?;
        state.serialize_field("workspace_corners_enabled", &self.workspace_corners_enabled)?;
        state.serialize_field("window_material", &self.window_material)?;
        state.serialize_field("backdrop_target", &self.backdrop_target)?;
        state.serialize_field("backdrop_opacity", &self.backdrop_opacity)?;
        state.serialize_field("titlebar_follows_sidebar", &self.titlebar_follows_sidebar)?;
        state.end()
    }
}

impl<'de> Deserialize<'de> for AppearanceSettings {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct PersistedAppearance {
            #[serde(default)]
            radius_xs: Option<f32>,
            #[serde(default)]
            radius_sm: Option<f32>,
            #[serde(default)]
            radius_md: Option<f32>,
            #[serde(default)]
            radius_lg: Option<f32>,
            #[serde(default)]
            standard_radius: Option<f32>,
            workspace_corners_enabled: bool,
            #[serde(default)]
            window_material: WindowMaterialMode,
            #[serde(default)]
            backdrop_target: BackdropTarget,
            #[serde(default = "default_backdrop_opacity")]
            backdrop_opacity: f32,
            #[serde(default = "default_titlebar_follows_sidebar")]
            titlebar_follows_sidebar: bool,
        }

        let persisted = PersistedAppearance::deserialize(deserializer)?;
        let has_scale = persisted.radius_xs.is_some()
            || persisted.radius_sm.is_some()
            || persisted.radius_md.is_some()
            || persisted.radius_lg.is_some();
        let radius_md = if has_scale {
            persisted
                .radius_md
                .or(persisted.standard_radius)
                .map(|value| normalize_radius(value, DEFAULT_RADIUS_MD))
                .unwrap_or(DEFAULT_RADIUS_MD)
        } else if let Some(standard) = persisted.standard_radius {
            normalize_legacy_standard_radius(standard)
        } else {
            DEFAULT_RADIUS_MD
        };
        let (radius_xs, radius_sm, radius_lg) = if has_scale {
            (
                persisted
                    .radius_xs
                    .map(|value| normalize_radius(value, DEFAULT_RADIUS_XS))
                    .unwrap_or(DEFAULT_RADIUS_XS),
                persisted
                    .radius_sm
                    .map(|value| normalize_radius(value, DEFAULT_RADIUS_SM))
                    .unwrap_or(DEFAULT_RADIUS_SM),
                persisted
                    .radius_lg
                    .map(|value| normalize_radius(value, DEFAULT_RADIUS_LG))
                    .unwrap_or(DEFAULT_RADIUS_LG),
            )
        } else if let Some(standard) = persisted.standard_radius {
            // Legacy single-slider JSON: keep the four-step offset for that restore only.
            let md = normalize_legacy_standard_radius(standard);
            (md - 8.0, md - 4.0, md + 4.0)
        } else {
            (DEFAULT_RADIUS_XS, DEFAULT_RADIUS_SM, DEFAULT_RADIUS_LG)
        };
        Ok(Self {
            radius_xs,
            radius_sm,
            radius_md,
            radius_lg,
            workspace_corners_enabled: persisted.workspace_corners_enabled,
            window_material: persisted.window_material,
            backdrop_target: persisted.backdrop_target,
            backdrop_opacity: Self::clamp_backdrop_opacity(persisted.backdrop_opacity),
            titlebar_follows_sidebar: persisted.titlebar_follows_sidebar,
        })
    }
}

/// Persistence helpers for [`AppearanceSettings`].
pub trait AppearanceSettingsStoreExt {
    /// Write this appearance into the application settings namespace.
    fn save_to_store(&self, store: &AppSettings, key: &str) -> Result<(), StoreError>;

    /// Restore from the application settings namespace. Returns `false` when absent.
    fn restore_from_store(&mut self, store: &AppSettings, key: &str) -> Result<bool, StoreError>;
}

impl AppearanceSettingsStoreExt for AppearanceSettings {
    fn save_to_store(&self, store: &AppSettings, key: &str) -> Result<(), StoreError> {
        let json = self
            .to_json()
            .map_err(|error| StoreError::new(error.to_string()))?;
        store.set(key, json)
    }

    fn restore_from_store(&mut self, store: &AppSettings, key: &str) -> Result<bool, StoreError> {
        let Some(restored) =
            store.restore_appearance(key, |raw| serde_json::from_str::<Self>(raw).ok())?
        else {
            return Ok(false);
        };
        *self = restored;
        Ok(true)
    }
}

fn default_backdrop_opacity() -> f32 {
    AppearanceSettings::DEFAULT_BACKDROP_OPACITY
}

fn default_titlebar_follows_sidebar() -> bool {
    true
}

fn replace_radius(slot: &mut f32, radius: f32, fallback: f32) -> bool {
    let radius = normalize_radius(radius, fallback);
    if (*slot - radius).abs() < f32::EPSILON {
        return false;
    }
    *slot = radius;
    true
}

fn normalize_radius(radius: f32, fallback: f32) -> f32 {
    if radius.is_finite() {
        radius.clamp(0.0, f32::from(AppearanceSettings::MAX_STANDARD_RADIUS))
    } else {
        fallback
    }
}

fn normalize_legacy_standard_radius(radius: f32) -> f32 {
    if radius.is_finite() {
        radius.clamp(
            f32::from(AppearanceSettings::MIN_STANDARD_RADIUS),
            f32::from(AppearanceSettings::MAX_STANDARD_RADIUS),
        )
    } else {
        DEFAULT_RADIUS_MD
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SettingsTabId(String);

impl SettingsTabId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SettingsTabId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<&str> for SettingsTabId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for SettingsTabId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingsTab {
    id: SettingsTabId,
    label: String,
    icon: Option<Icon>,
    group: Option<Arc<str>>,
    full_page: bool,
}

impl SettingsTab {
    pub fn new(id: impl Into<SettingsTabId>, label: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            group: None,
            full_page: false,
        }
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn group(mut self, group: impl Into<Arc<str>>) -> Self {
        let group = group.into();
        self.group = (!group.is_empty()).then_some(group);
        self
    }

    pub fn full_page(mut self, full_page: bool) -> Self {
        self.full_page = full_page;
        self
    }

    pub fn id(&self) -> &SettingsTabId {
        &self.id
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub fn icon_value(&self) -> Option<Icon> {
        self.icon
    }

    pub fn group_value(&self) -> Option<&str> {
        self.group.as_deref()
    }

    pub fn full_page_value(&self) -> bool {
        self.full_page
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsError {
    EmptyTabs,
    DuplicateTab(SettingsTabId),
    UnknownDefault(SettingsTabId),
    UnknownAliasTarget(SettingsTabId),
}

impl fmt::Display for SettingsError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyTabs => formatter.write_str("settings requires at least one tab"),
            Self::DuplicateTab(id) => write!(formatter, "settings tab `{id}` is duplicated"),
            Self::UnknownDefault(id) => write!(formatter, "default settings tab `{id}` is unknown"),
            Self::UnknownAliasTarget(id) => {
                write!(formatter, "settings alias target `{id}` is unknown")
            }
        }
    }
}

impl std::error::Error for SettingsError {}

#[derive(Debug, Clone, PartialEq)]
pub struct SettingsModel {
    tabs: Vec<SettingsTab>,
    default_tab: SettingsTabId,
    aliases: HashMap<SettingsTabId, SettingsTabId>,
    hide_header: bool,
}

impl SettingsModel {
    pub fn new(
        default_tab: impl Into<SettingsTabId>,
        tabs: impl IntoIterator<Item = SettingsTab>,
    ) -> Result<Self, SettingsError> {
        let tabs: Vec<_> = tabs.into_iter().collect();
        if tabs.is_empty() {
            return Err(SettingsError::EmptyTabs);
        }
        let mut ids = HashSet::new();
        for tab in &tabs {
            if !ids.insert(tab.id.clone()) {
                return Err(SettingsError::DuplicateTab(tab.id.clone()));
            }
        }
        let default_tab = default_tab.into();
        if !ids.contains(&default_tab) {
            return Err(SettingsError::UnknownDefault(default_tab));
        }
        Ok(Self {
            tabs,
            default_tab,
            aliases: HashMap::new(),
            hide_header: false,
        })
    }

    pub fn with_alias(
        mut self,
        alias: impl Into<SettingsTabId>,
        target: impl Into<SettingsTabId>,
    ) -> Result<Self, SettingsError> {
        let target = target.into();
        if self.tab(&target).is_none() {
            return Err(SettingsError::UnknownAliasTarget(target));
        }
        self.aliases.insert(alias.into(), target);
        Ok(self)
    }

    pub fn hide_header(mut self, hide_header: bool) -> Self {
        self.hide_header = hide_header;
        self
    }

    pub fn tabs(&self) -> &[SettingsTab] {
        &self.tabs
    }

    pub fn default_tab(&self) -> &SettingsTabId {
        &self.default_tab
    }

    pub fn hide_header_value(&self) -> bool {
        self.hide_header
    }

    pub fn tab(&self, id: &SettingsTabId) -> Option<&SettingsTab> {
        self.tabs.iter().find(|tab| &tab.id == id)
    }

    pub fn normalize(&self, id: &SettingsTabId) -> SettingsTabId {
        let resolved = self.aliases.get(id).unwrap_or(id);
        if self.tab(resolved).is_some() {
            resolved.clone()
        } else {
            self.default_tab.clone()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SettingsState {
    active_tab: SettingsTabId,
}

impl SettingsState {
    pub fn new(model: &SettingsModel) -> Self {
        Self {
            active_tab: model.default_tab.clone(),
        }
    }

    pub fn active_tab(&self) -> &SettingsTabId {
        &self.active_tab
    }

    pub fn active_view<'a>(&self, model: &'a SettingsModel) -> &'a SettingsTab {
        let normalized = model.normalize(&self.active_tab);
        model
            .tab(&normalized)
            .expect("normalized settings tab must exist")
    }

    pub fn select(&mut self, model: &SettingsModel, id: &SettingsTabId) -> bool {
        let normalized = model.normalize(id);
        let changed = self.active_tab != normalized;
        self.active_tab = normalized;
        changed
    }

    pub fn to_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn restore_json(
        &mut self,
        model: &SettingsModel,
        value: &str,
    ) -> Result<(), serde_json::Error> {
        let restored: Self = serde_json::from_str(value)?;
        self.active_tab = model.normalize(&restored.active_tab);
        Ok(())
    }
}

/// Appearance settings events shared by backend-neutral hosts.
///
/// Kept next to settings data so hosts and Runtime can share the same contract
/// without depending on settings-section widgets.
#[derive(Debug, Clone, PartialEq)]
pub enum AppearanceEvent {
    Theme(ThemeId),
    StandardRadius(u8),
    WorkspaceCorners(bool),
    WindowMaterial(WindowMaterialMode),
    BackdropTarget(BackdropTarget),
    BackdropOpacity(f32),
    TitlebarFollowsSidebar(bool),
    /// Restore appearance defaults **and** theme.
    ///
    /// Matches Lilia's `resetAppearanceDefaults`: hosts must
    /// call [`AppearanceSettings::reset`] and set theme to
    /// The built-in Light theme (`nana.light`).
    /// `AppearanceSettings` itself does not store theme; theme lives on the host.
    Reset,
}

#[cfg(test)]
mod tests {
    use super::{
        AppearancePreference, AppearanceSettings, AppearanceSettingsStoreExt as _, BackdropTarget,
        SettingsError, SettingsModel, SettingsState, SettingsTab, SettingsTabId, ThemePreference,
        WindowMaterialMode,
    };

    use nana_ui_core::{ThemeAppearance, ThemeId, UI_METRICS};
    use nana_ui_platform::{AppSettings, memory_store};

    #[test]
    fn theme_preference_round_trips_owned_ids_and_defaults_missing_ids() {
        let preference = ThemePreference {
            theme_id: ThemeId::from_owned("user.sunset"),
        };
        let encoded = serde_json::to_string(&preference).unwrap();
        let restored: ThemePreference = serde_json::from_str(&encoded).unwrap();
        assert_eq!(restored, preference);

        let legacy: ThemePreference = serde_json::from_str("{}").unwrap();
        assert_eq!(legacy.theme_id, ThemeId::new("nana.light"));
    }

    #[test]
    fn appearance_bundle_persists_theme_id_and_legacy_defaults_to_light() {
        let appearance = AppearanceSettings::default();
        let id = ThemeId::from_owned("user.sunset");
        let json = appearance.to_json_with_theme_id(&id).unwrap();
        let mut restored = AppearanceSettings::default();
        assert_eq!(restored.restore_json_with_theme_id(&json).unwrap(), id);
        assert_eq!(
            serde_json::from_str::<AppearancePreference>(&appearance.to_json().unwrap())
                .unwrap()
                .theme_id,
            ThemeId::new("nana.light")
        );
    }

    #[test]
    fn appearance_settings_roundtrip_through_store() {
        let store = AppSettings::new(memory_store());
        let original = AppearanceSettings::default();
        original
            .save_to_store(&store, "gallery")
            .expect("appearance saves");
        let mut restored = AppearanceSettings::new(4.0);
        assert!(
            restored
                .restore_from_store(&store, "gallery")
                .expect("appearance restores")
        );
        assert_eq!(
            restored.to_json().unwrap(),
            original.to_json().unwrap(),
            "store roundtrip must preserve appearance JSON"
        );
        assert!(
            !restored
                .restore_from_store(&store, "missing")
                .expect("missing key")
        );
    }

    fn model() -> SettingsModel {
        SettingsModel::new(
            "appearance",
            [
                SettingsTab::new("appearance", "外观"),
                SettingsTab::new("workspace", "工作区"),
            ],
        )
        .expect("valid settings model")
        .with_alias("layout", "workspace")
        .expect("valid settings alias")
    }

    #[test]
    fn settings_model_rejects_invalid_navigation_contracts() {
        assert_eq!(
            SettingsModel::new("appearance", []).expect_err("empty tabs"),
            SettingsError::EmptyTabs
        );
        assert_eq!(
            SettingsModel::new(
                "appearance",
                [
                    SettingsTab::new("appearance", "外观"),
                    SettingsTab::new("appearance", "重复"),
                ],
            )
            .expect_err("duplicate tab"),
            SettingsError::DuplicateTab(SettingsTabId::from("appearance"))
        );
        assert_eq!(
            SettingsModel::new("missing", [SettingsTab::new("appearance", "外观")])
                .expect_err("unknown default"),
            SettingsError::UnknownDefault(SettingsTabId::from("missing"))
        );
        assert_eq!(
            SettingsModel::new("appearance", [SettingsTab::new("appearance", "外观")])
                .expect("base model")
                .with_alias("legacy", "removed")
                .expect_err("unknown alias target"),
            SettingsError::UnknownAliasTarget(SettingsTabId::from("removed"))
        );
    }

    #[test]
    fn settings_state_resolves_aliases_and_unknown_values() {
        let model = model();
        let mut state = SettingsState::new(&model);

        assert!(state.select(&model, &SettingsTabId::from("layout")));
        assert_eq!(state.active_tab().as_str(), "workspace");

        assert!(state.select(&model, &SettingsTabId::from("removed")));
        assert_eq!(state.active_tab().as_str(), "appearance");
    }

    #[test]
    fn settings_state_round_trip_normalizes_persisted_keys() {
        let model = model();
        let mut state = SettingsState::new(&model);
        state.select(&model, &SettingsTabId::from("workspace"));
        let encoded = state.to_json().expect("settings serialize");

        let mut restored = SettingsState::new(&model);
        restored
            .restore_json(&model, &encoded)
            .expect("settings restore");
        assert_eq!(restored, state);

        restored
            .restore_json(&model, r#"{"active_tab":"layout"}"#)
            .expect("legacy alias restores");
        assert_eq!(restored.active_tab().as_str(), "workspace");

        restored
            .restore_json(&model, r#"{"active_tab":"removed"}"#)
            .expect("removed tab restores");
        assert_eq!(restored.active_tab().as_str(), "appearance");
    }

    #[test]
    fn appearance_exposes_four_radii_without_deriving() {
        let mut appearance = AppearanceSettings::default();

        assert_eq!(appearance.standard_radius(), 10.0);
        assert_eq!(appearance.radius_xs(), 2.0);
        assert_eq!(appearance.radius_sm(), 6.0);
        assert_eq!(appearance.radius_md(), 10.0);
        assert_eq!(appearance.radius_lg(), 14.0);
        assert!(appearance.workspace_corners_enabled());
        assert_eq!(appearance.window_material(), WindowMaterialMode::Solid);
        assert!(!WindowMaterialMode::Translucent.wants_native());
        assert!(WindowMaterialMode::Mica.wants_native());
        assert!(WindowMaterialMode::Translucent.wants_transparent_surface());
        assert_eq!(appearance.backdrop_target(), BackdropTarget::Sidebar);
        assert!(
            (appearance.backdrop_opacity() - AppearanceSettings::DEFAULT_BACKDROP_OPACITY).abs()
                < f32::EPSILON
        );
        assert!(appearance.titlebar_follows_sidebar());
        assert_eq!(appearance.metrics(), UI_METRICS);

        assert!(appearance.set_standard_radius(24.0));
        assert_eq!(appearance.standard_radius(), 24.0);
        assert_eq!(appearance.metrics().radius_xs, 2.0);
        assert_eq!(appearance.metrics().radius_sm, 6.0);
        assert_eq!(appearance.metrics().radius_md, 24.0);
        assert_eq!(appearance.metrics().radius_lg, 14.0);

        assert!(appearance.set_radius_xs(4.0));
        assert!(appearance.set_radius_sm(8.0));
        assert!(appearance.set_radius_lg(18.0));
        assert_eq!(
            (
                appearance.radius_xs(),
                appearance.radius_sm(),
                appearance.radius_lg()
            ),
            (4.0, 8.0, 18.0)
        );
        assert!(
            appearance.metrics().radius_xl > appearance.metrics().radius_lg,
            "raising lg must not leave the rounder step behind it"
        );
        assert!(
            appearance.metrics().radius_xxl > appearance.metrics().radius_xl,
            "raising lg must not leave the 2xl step behind the xl one"
        );

        assert!(appearance.set_standard_radius(80.0));
        assert_eq!(appearance.standard_radius(), 28.0);
        assert!(appearance.set_standard_radius(f32::NAN));
        assert_eq!(appearance.standard_radius(), UI_METRICS.radius_md);

        assert!(appearance.set_workspace_corners_enabled(false));
        assert!(appearance.set_window_material(WindowMaterialMode::Translucent));
        assert!(appearance.set_backdrop_target(BackdropTarget::Main));
        assert!(appearance.set_backdrop_opacity(0.5));
        assert!(appearance.set_titlebar_follows_sidebar(false));
        assert!(appearance.set_standard_radius(8.0));
        assert!(appearance.reset());
        assert_eq!(appearance.metrics(), UI_METRICS);
        assert!(appearance.workspace_corners_enabled());
        assert_eq!(appearance.window_material(), WindowMaterialMode::Solid);
        assert_eq!(appearance.backdrop_target(), BackdropTarget::Sidebar);
        assert!(appearance.titlebar_follows_sidebar());
        assert!(!appearance.reset());
        assert_eq!(
            AppearanceSettings::RESET_THEME,
            ThemeAppearance::Light,
            "Reset must restore Light to match Lilia resetAppearanceDefaults"
        );
    }

    #[test]
    fn appearance_round_trip_normalizes_persisted_values() {
        let persisted = AppearanceSettings::default();
        let encoded = persisted.to_json().expect("appearance serializes");
        let mut restored = AppearanceSettings::default();
        restored
            .restore_json(&encoded)
            .expect("appearance restores");
        assert_eq!(restored.radius_xs(), 2.0);
        assert_eq!(restored.radius_sm(), 6.0);
        assert_eq!(restored.radius_md(), 10.0);
        assert_eq!(restored.radius_lg(), 14.0);

        restored
            .restore_json(
                r#"{
                    "standard_radius": -4.0,
                    "workspace_corners_enabled": false,
                    "window_material": "translucent",
                    "backdrop_target": "main",
                    "backdrop_opacity": 2.0,
                    "titlebar_follows_sidebar": false
                }"#,
            )
            .expect("legacy standard_radius restores");

        assert_eq!(restored.standard_radius(), 8.0);
        assert_eq!(restored.metrics().radius_xs, 0.0);
        assert_eq!(restored.metrics().radius_sm, 4.0);
        assert_eq!(restored.metrics().radius_md, 8.0);
        assert_eq!(restored.metrics().radius_lg, 12.0);
        assert!(!restored.workspace_corners_enabled());
        assert_eq!(restored.window_material(), WindowMaterialMode::Translucent);
        assert_eq!(restored.backdrop_target(), BackdropTarget::Main);
        assert!(
            (restored.backdrop_opacity() - AppearanceSettings::MAX_BACKDROP_OPACITY).abs()
                < f32::EPSILON
        );
        assert!(!restored.titlebar_follows_sidebar());

        let legacy = serde_json::json!({ "metrics": UI_METRICS });
        assert!(
            restored.restore_json(&legacy.to_string()).is_err(),
            "legacy metrics format must be rejected"
        );
        assert!(
            restored
                .restore_json(r#"{"standard_radius":10.0}"#)
                .is_err(),
            "appearance settings without the corner switch must be rejected"
        );

        restored
            .restore_json(r#"{"standard_radius":12.0,"workspace_corners_enabled":true}"#)
            .expect("legacy appearance without material fields restores with defaults");
        assert_eq!(restored.window_material(), WindowMaterialMode::Solid);
        assert_eq!(restored.backdrop_target(), BackdropTarget::Sidebar);
        assert!(
            (restored.backdrop_opacity() - AppearanceSettings::DEFAULT_BACKDROP_OPACITY).abs()
                < f32::EPSILON
        );
        assert!(restored.titlebar_follows_sidebar());
        assert_eq!(restored.standard_radius(), 12.0);
        assert_eq!(restored.radius_xs(), 4.0);
        assert_eq!(restored.radius_sm(), 8.0);
        assert_eq!(restored.radius_lg(), 16.0);
    }
}
