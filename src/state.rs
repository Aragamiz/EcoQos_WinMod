//! Shared runtime state across the UI, shell, display, efficiency, and mod threads.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

use crate::config::Config;

pub const WM_APP_OSD: u32 = WM_APP + 10;
pub const WM_APP_NOTICE: u32 = WM_APP + 11;

/// Normalized power-mode tier reported by built-in or vendor Mod probes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum VendorPowerTier {
    Unknown = 0,
    Eco = 1,
    Balanced = 2,
    Performance = 3,
}

impl VendorPowerTier {
    pub fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Eco,
            2 => Self::Balanced,
            3 => Self::Performance,
            _ => Self::Unknown,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Unknown => "未检测到",
            Self::Eco => "省电 / 静谧",
            Self::Balanced => "平衡 / 智能",
            Self::Performance => "高性能 / 狂暴",
        }
    }
}

pub struct Shared {
    pub config: RwLock<Config>,
    pub display_status: Mutex<String>,
    pub config_notice: Mutex<String>,
    pub osd_queue: Mutex<VecDeque<String>>,
    pub shell_window: AtomicIsize,
    pub show_requested: AtomicBool,
    pub exit_requested: AtomicBool,
    pub autostart_toggle_requested: AtomicBool,
    pub console_toggle_requested: AtomicBool,
    pub efficiency_count: AtomicUsize,
    /// Current background EcoQoS target core group (`0` = idle/paused, `1` = E cores,
    /// `2` = LPE cores, `3` = pure EcoQoS without E/LPE preference).
    pub eco_bg_target: AtomicU8,
    pub core_rule_count: AtomicUsize,
    /// Normalized power tier from active vendor/Windows power-mode probe (`VendorPowerTier as u8`).
    pub vendor_power_tier: AtomicU8,
    /// Human-readable mode label reported by the active probe (e.g. "小米 · 续航省电").
    pub vendor_power_label: Mutex<String>,
    /// Bumped whenever installed/enabled mods change so the mod runner reloads immediately.
    pub mods_generation: AtomicU64,
    pub config_text: Mutex<String>,
    pub config_generation: AtomicU64,
    wake_ui: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
}

impl Shared {
    pub fn new(config: Config) -> Arc<Self> {
        Arc::new(Self {
            config: RwLock::new(config),
            display_status: Mutex::new(String::new()),
            config_notice: Mutex::new(String::new()),
            osd_queue: Mutex::new(VecDeque::new()),
            shell_window: AtomicIsize::new(0),
            show_requested: AtomicBool::new(false),
            exit_requested: AtomicBool::new(false),
            autostart_toggle_requested: AtomicBool::new(false),
            console_toggle_requested: AtomicBool::new(false),
            efficiency_count: AtomicUsize::new(0),
            eco_bg_target: AtomicU8::new(0),
            core_rule_count: AtomicUsize::new(0),
            vendor_power_tier: AtomicU8::new(VendorPowerTier::Unknown as u8),
            vendor_power_label: Mutex::new(String::new()),
            mods_generation: AtomicU64::new(0),
            config_text: Mutex::new(String::new()),
            config_generation: AtomicU64::new(0),
            wake_ui: Mutex::new(None),
        })
    }

    pub fn set_shell_window(&self, window: HWND) {
        self.shell_window.store(window.0 as isize, Ordering::SeqCst);
    }

    pub fn queue_osd(&self, text: String) {
        if let Ok(mut queue) = self.osd_queue.lock() {
            queue.clear();
            queue.push_back(text);
        }
        let raw = self.shell_window.load(Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                let window = HWND(raw as *mut core::ffi::c_void);
                let _ = PostMessageW(Some(window), WM_APP_OSD, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn set_efficiency_count(&self, count: usize) {
        self.efficiency_count.store(count, Ordering::SeqCst);
    }

    pub fn efficiency_count(&self) -> usize {
        self.efficiency_count.load(Ordering::SeqCst)
    }

    pub fn set_eco_bg_target(&self, code: u8) {
        self.eco_bg_target.store(code, Ordering::SeqCst);
    }

    pub fn eco_bg_target_label(&self) -> &'static str {
        match self.eco_bg_target.load(Ordering::SeqCst) {
            1 => "E 核优先",
            2 => "LPE 核优先",
            3 => "纯 EcoQoS",
            _ => "未接管",
        }
    }

    pub fn set_core_rule_count(&self, count: usize) {
        self.core_rule_count.store(count, Ordering::SeqCst);
    }

    pub fn core_rule_count(&self) -> usize {
        self.core_rule_count.load(Ordering::SeqCst)
    }

    pub fn set_vendor_power(&self, tier: VendorPowerTier, label: String) {
        self.vendor_power_tier.store(tier as u8, Ordering::SeqCst);
        if let Ok(mut slot) = self.vendor_power_label.lock() {
            *slot = label;
        }
        self.wake_ui();
    }

    pub fn vendor_power_tier(&self) -> VendorPowerTier {
        VendorPowerTier::from_u8(self.vendor_power_tier.load(Ordering::Relaxed))
    }

    pub fn vendor_power_label(&self) -> String {
        self.vendor_power_label
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    pub fn bump_mods_generation(&self) {
        self.mods_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn set_display_status(&self, text: String) {
        if let Ok(mut slot) = self.display_status.lock() {
            *slot = text;
        }
    }

    pub fn display_status(&self) -> String {
        self.display_status
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    pub fn set_config_notice(&self, text: String) {
        if let Ok(mut slot) = self.config_notice.lock() {
            *slot = text;
        }
    }

    pub fn config_notice(&self) -> String {
        self.config_notice
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    pub fn apply_external_config(&self, text: String, config: Config) {
        if let Ok(mut slot) = self.config.write() {
            *slot = config;
        }
        if let Ok(mut applied) = self.config_text.lock() {
            *applied = text;
        }
        self.config_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn applied_text(&self) -> String {
        self.config_text
            .lock()
            .map(|v| v.clone())
            .unwrap_or_default()
    }

    pub fn set_wake_ui(&self, wake: Box<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.wake_ui.lock() {
            *slot = Some(wake);
        }
    }

    pub fn wake_ui(&self) {
        if let Ok(slot) = self.wake_ui.lock() {
            if let Some(wake) = slot.as_ref() {
                wake();
            }
        }
    }
}
