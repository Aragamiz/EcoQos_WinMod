//! Persistent JSON configuration for EcoQoS WinMod (`%LOCALAPPDATA%\EcoQoS_WinMod\config.json`).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::topology::CoreTier;

pub const OSD_HOLD_DEFAULT_MS: u32 = 5_000;
pub const OSD_HOLD_RANGE: (u32, u32) = (1_000, 20_000);
pub const DEFAULT_MOD_REGISTRY_URL: &str =
    "https://raw.githubusercontent.com/Aragamiz/EcoQos_WinMod/main/mods/registry.json";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct LogConfig {
    pub console: bool,
    pub directory: String,
}

impl LogConfig {
    pub fn resolved_directory(&self) -> PathBuf {
        let trimmed = self.directory.trim();
        if trimmed.is_empty() {
            data_dir()
        } else {
            PathBuf::from(trimmed)
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Profile {
    /// Target refresh rate of the internal panel in Hz; `0` = leave alone.
    pub refresh: u32,
    /// Target HDR state of the internal panel; `None` = leave alone.
    pub hdr: Option<bool>,
    /// Optional command to run on profile entry (no console window).
    pub command: String,
}

impl Default for Profile {
    fn default() -> Self {
        Self {
            refresh: 60,
            hdr: Some(false),
            command: String::new(),
        }
    }
}

impl Profile {
    pub fn normalize(&mut self) {
        self.command = self.command.trim().to_string();
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProfileMode {
    #[default]
    BatterySaver,
    AcDc,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSwitchAction {
    #[default]
    Direct,
    Notify,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ProfilesConfig {
    pub enabled: bool,
    pub mode: ProfileMode,
    pub action: ProfileSwitchAction,
    pub high: Profile,
    pub medium: Profile,
    pub eco: Profile,
    pub high_only_on_ac: bool,
    pub poll_ms: u64,
}

impl Default for ProfilesConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: ProfileMode::BatterySaver,
            action: ProfileSwitchAction::Direct,
            high: Profile {
                refresh: 0, // 0 = auto-pick highest or leave alone until user sets
                hdr: None,
                command: String::new(),
            },
            medium: Profile {
                refresh: 60,
                hdr: Some(false),
                command: String::new(),
            },
            eco: Profile {
                refresh: 60,
                hdr: Some(false),
                command: String::new(),
            },
            high_only_on_ac: true,
            poll_ms: 2000,
        }
    }
}

impl ProfilesConfig {
    pub fn normalize(&mut self) {
        self.high.normalize();
        self.medium.normalize();
        self.eco.normalize();
        self.poll_ms = self.poll_ms.clamp(500, 60_000);
    }

    pub fn select(&self, on_ac: bool, saver_on: bool) -> (&Profile, &'static str) {
        match self.mode {
            ProfileMode::AcDc => {
                if on_ac {
                    (&self.high, "high")
                } else if saver_on {
                    (&self.eco, "eco")
                } else {
                    (&self.medium, "medium")
                }
            }
            ProfileMode::BatterySaver => {
                if saver_on {
                    (&self.eco, "eco")
                } else if on_ac || !self.high_only_on_ac {
                    (&self.high, "high")
                } else {
                    (&self.medium, "medium")
                }
            }
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoreGroup {
    P,
    E,
    #[default]
    Lpe,
    PE,
    ELpe,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CoreBindMode {
    #[default]
    Prefer,
    Pin,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct CoreRule {
    pub enabled: bool,
    pub process: String,
    pub cores: CoreGroup,
    pub mode: CoreBindMode,
    pub include_children: bool,
}

impl Default for CoreRule {
    fn default() -> Self {
        Self {
            enabled: true,
            process: String::new(),
            cores: CoreGroup::Lpe,
            mode: CoreBindMode::Prefer,
            include_children: true,
        }
    }
}

fn default_true_eco() -> bool {
    true
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct EfficiencyConfig {
    pub enabled: bool,
    pub eco_qos_enabled: bool,
    #[serde(default = "default_true_eco")]
    pub eco_qos_on_ac: bool,
    pub prefer_lpe_for_background: bool,
    pub lpe_on_battery: bool,
    pub lpe_on_battery_saver: bool,
    pub lpe_on_dc_power_saving: bool,
    pub lpe_on_battery_below: bool,
    pub lpe_battery_threshold: u8,
    pub ignore: Vec<String>,
    pub interval_ms: u32,
    pub core_rules: Vec<CoreRule>,
}

impl Default for EfficiencyConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            eco_qos_enabled: true,
            eco_qos_on_ac: true,
            prefer_lpe_for_background: false,
            lpe_on_battery: false,
            lpe_on_battery_saver: false,
            lpe_on_dc_power_saving: false,
            lpe_on_battery_below: false,
            lpe_battery_threshold: 50,
            ignore: Vec::new(),
            interval_ms: 2000,
            core_rules: Vec::new(),
        }
    }
}

impl EfficiencyConfig {
    pub fn normalize(&mut self) {
        self.interval_ms = self.interval_ms.clamp(1000, 30_000);
        self.lpe_battery_threshold = self.lpe_battery_threshold.clamp(5, 100);
        self.ignore = self
            .ignore
            .iter()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .collect();
        for rule in &mut self.core_rules {
            rule.process = rule.process.trim().to_string();
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(default)]
pub struct TopologyConfig {
    /// When true, `core_tiers` overrides auto-detected P / E / LPE tiers per physical `core_index`.
    pub manual_override: bool,
    pub core_tiers: HashMap<u8, CoreTier>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct ModsConfig {
    /// Active installed mod IDs (in priority order).
    pub enabled_ids: Vec<String>,
    /// Remote GitHub registry JSON URL for browsing & pulling vendor mods.
    pub registry_url: String,
}

impl Default for ModsConfig {
    fn default() -> Self {
        Self {
            enabled_ids: vec!["windows-power-overlay".to_string()],
            registry_url: DEFAULT_MOD_REGISTRY_URL.to_string(),
        }
    }
}

impl ModsConfig {
    pub fn normalize(&mut self) {
        if self.registry_url.trim().is_empty() {
            self.registry_url = DEFAULT_MOD_REGISTRY_URL.to_string();
        }
        self.enabled_ids.retain(|id| !id.trim().is_empty());
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct OsdConfig {
    pub enabled: bool,
    pub duration_ms: u32,
}

impl Default for OsdConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            duration_ms: OSD_HOLD_DEFAULT_MS,
        }
    }
}

impl OsdConfig {
    pub fn normalize(&mut self) {
        self.duration_ms = self
            .duration_ms
            .clamp(OSD_HOLD_RANGE.0, OSD_HOLD_RANGE.1);
    }
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub log: LogConfig,
    pub start_with_windows: bool,
    pub show_tray_icon: bool,
    pub osd: OsdConfig,
    pub efficiency: EfficiencyConfig,
    pub profiles: ProfilesConfig,
    pub topology: TopologyConfig,
    pub mods: ModsConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: 1,
            log: LogConfig::default(),
            start_with_windows: false,
            show_tray_icon: true,
            osd: OsdConfig::default(),
            efficiency: EfficiencyConfig::default(),
            profiles: ProfilesConfig::default(),
            topology: TopologyConfig::default(),
            mods: ModsConfig::default(),
        }
    }
}

impl Config {
    pub fn normalize(&mut self) {
        self.osd.normalize();
        self.efficiency.normalize();
        self.profiles.normalize();
        self.mods.normalize();
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub struct StartupPreview {
    log: LogConfig,
}

impl StartupPreview {
    pub fn console(&self) -> bool {
        self.log.console
    }
    pub fn log_directory(&self) -> PathBuf {
        self.log.resolved_directory()
    }
}

pub fn startup_preview() -> StartupPreview {
    fs::read_to_string(config_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("EcoQoS_WinMod")
}

pub fn mods_dir() -> PathBuf {
    data_dir().join("mods")
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load() -> Config {
    let path = config_path();
    let mut config = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str::<Config>(&text).unwrap_or_default(),
        Err(_) => Config::default(),
    };
    config.normalize();
    config
}

pub fn save(config: &Config) -> Result<(), String> {
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    write_text(&config_path(), &text)
}

pub fn write_text(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, text).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}
