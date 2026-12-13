//! Pluggable multi-brand power-mode detection engine.
//!
//! Supports:
//! - Built-in universal Windows Power Overlay detection (zero plugins needed)
//! - Declarative JSON vendor Mods (`%LOCALAPPDATA%\EcoQoS_WinMod\mods\*.json`)
//!   pulled on demand from GitHub (`mods/registry.json`) or imported locally:
//!   - `windows_overlay`: Windows ActiveOverlayAc/DcPowerScheme GUIDs
//!   - `registry`: Read-only HKLM/HKCU DWORD or string values written by vendor utilities
//!   - `wmi_event`: Read-only WMI event byte-prefix matching (e.g. Xiaomi `HID_EVENT20`)

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::core::{BSTR, GUID, PCWSTR};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CoUninitialize,
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_AUTHN_LEVEL_DEFAULT, RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE,
    KEY_READ, REG_DWORD, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::{VariantClear, VARIANT, VT_ARRAY, VT_UI1};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY,
};

use crate::state::{Shared, VendorPowerTier};

const CLSID_WBEM_LOCATOR: GUID = GUID::from_u128(0x4590_f811_1d3a_11d0_891f_00aa_004b_2e24);

/// Windows built-in Power Overlay GUIDs.
const OVERLAY_BETTER_BATTERY: &str = "961cc777-2547-4f9d-8174-7d86181b8a7a";
const OVERLAY_BETTER_PERFORMANCE: &str = "3af9b8d9-7c97-431d-ad78-34a8bfea439f";
const OVERLAY_BEST_PERFORMANCE: &str = "ded574b5-45a0-4f42-8737-46345c09c238";

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModeMapping {
    /// `"eco"` | `"balanced"` | `"performance"`
    pub tier: String,
    pub label: String,
}

impl ModeMapping {
    pub fn parsed_tier(&self) -> VendorPowerTier {
        match self.tier.trim().to_ascii_lowercase().as_str() {
            "eco" | "battery" | "silent" | "quiet" => VendorPowerTier::Eco,
            "balanced" | "smart" | "normal" => VendorPowerTier::Balanced,
            "performance" | "turbo" | "beast" | "sport" => VendorPowerTier::Performance,
            _ => VendorPowerTier::Unknown,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RegRoot {
    Hklm,
    Hkcu,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ModProbe {
    WindowsOverlay,
    Registry {
        root: RegRoot,
        path: String,
        value: String,
        map: HashMap<String, ModeMapping>,
    },
    WmiEvent {
        namespace: String,
        class: String,
        property: String,
        map: HashMap<String, ModeMapping>,
    },
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct PowerModeMod {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub match_manufacturers: Vec<String>,
    pub probe: ModProbe,
    #[serde(skip)]
    pub builtin: bool,
}

impl PowerModeMod {
    pub fn matches_machine(&self, manufacturer: &str, model: &str) -> bool {
        if self.match_manufacturers.is_empty() {
            return false;
        }
        let mfr = manufacturer.to_ascii_lowercase();
        let mdl = model.to_ascii_lowercase();
        self.match_manufacturers.iter().any(|pat| {
            let p = pat.trim().to_ascii_lowercase();
            p == "*" || (!p.is_empty() && (mfr.contains(&p) || mdl.contains(&p)))
        })
    }
}

/// Entry inside remote `mods/registry.json`.
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub brand: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub match_manufacturers: Vec<String>,
    pub download_url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ModRegistry {
    pub mods: Vec<RegistryEntry>,
}

/// Cached `(SystemManufacturer, SystemProductName)` from BIOS registry.
pub fn machine_identity() -> &'static (String, String) {
    static ID: OnceLock<(String, String)> = OnceLock::new();
    ID.get_or_init(|| {
        let mfr = read_reg_string(
            HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\BIOS",
            "SystemManufacturer",
        )
        .unwrap_or_else(|| "Unknown".to_string());
        let model = read_reg_string(
            HKEY_LOCAL_MACHINE,
            r"HARDWARE\DESCRIPTION\System\BIOS",
            "SystemProductName",
        )
        .unwrap_or_else(|| "Unknown".to_string());
        (mfr.trim().to_string(), model.trim().to_string())
    })
}

/// Built-in universal Windows Power Overlay Mod (always available without download).
pub fn builtin_windows_mod() -> PowerModeMod {
    PowerModeMod {
        id: "windows-power-overlay".to_string(),
        name: "Windows 原生电源模式（通用）".to_string(),
        brand: "Universal".to_string(),
        version: "1.0.0".to_string(),
        description: "免插件读取 Windows 最佳能效 / 平衡 / 最佳性能 电源覆盖档位，任意笔记本通用。".to_string(),
        match_manufacturers: vec!["*".to_string()],
        probe: ModProbe::WindowsOverlay,
        builtin: true,
    }
}

/// Load built-in + locally installed `%LOCALAPPDATA%\EcoQoS_WinMod\mods\*.json`.
pub fn list_installed_mods() -> Vec<PowerModeMod> {
    let mut list = vec![builtin_windows_mod()];
    let dir = crate::config::mods_dir();
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                if let Ok(m) = serde_json::from_str::<PowerModeMod>(&text) {
                    if !list.iter().any(|existing| existing.id == m.id) {
                        list.push(m);
                    }
                }
            }
        }
    }
    list
}

/// Fetch remote `mods/registry.json` via native WinHTTP.
pub fn fetch_registry(url: &str) -> Result<ModRegistry, String> {
    let bytes = crate::updater::https_get_url(url)?;
    serde_json::from_slice::<ModRegistry>(&bytes)
        .map_err(|e| format!("解析插件目录失败：{e}"))
}

/// Download and install a Mod JSON from a registry entry into `%LOCALAPPDATA%\EcoQoS_WinMod\mods\`.
pub fn install_remote_mod(entry: &RegistryEntry) -> Result<PowerModeMod, String> {
    let bytes = crate::updater::https_get_url(&entry.download_url)?;
    let parsed: PowerModeMod =
        serde_json::from_slice(&bytes).map_err(|e| format!("插件 JSON 格式无效：{e}"))?;
    let dir = crate::config::mods_dir();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let file = mod_file_path(&parsed.id);
    let pretty = serde_json::to_string_pretty(&parsed).map_err(|e| e.to_string())?;
    fs::write(&file, pretty).map_err(|e| e.to_string())?;
    Ok(parsed)
}

/// Delete a locally installed non-builtin Mod.
pub fn remove_installed_mod(id: &str) -> Result<(), String> {
    if id == "windows-power-overlay" {
        return Err("内置通用插件不可删除".to_string());
    }
    let path = mod_file_path(id);
    if path.exists() {
        fs::remove_file(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn mod_file_path(id: &str) -> PathBuf {
    let safe: String = id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    crate::config::mods_dir().join(format!("{safe}.json"))
}

/// Start the background Mod runner thread (polling probes + WMI event listeners).
pub fn spawn(shared: Arc<Shared>) {
    let spawned = std::thread::Builder::new()
        .name("mods-runner".to_string())
        .spawn(move || run_loop(shared));
    if let Err(err) = spawned {
        crate::log::line(&format!("mods: thread spawn failed: {err}"));
    }
}

fn run_loop(shared: Arc<Shared>) {
    let mut last_gen = u64::MAX;
    let mut active_mods: Vec<PowerModeMod> = Vec::new();
    let mut wmi_started: HashMap<String, bool> = HashMap::new();

    loop {
        let cur_gen = shared.mods_generation.load(Ordering::Relaxed);
        let enabled_ids = shared
            .config
            .read()
            .map(|c| c.mods.enabled_ids.clone())
            .unwrap_or_default();

        if cur_gen != last_gen {
            last_gen = cur_gen;
            let installed = list_installed_mods();
            active_mods = enabled_ids
                .iter()
                .filter_map(|id| installed.iter().find(|m| &m.id == id).cloned())
                .collect();

            for m in &active_mods {
                if let ModProbe::WmiEvent {
                    namespace,
                    class,
                    property,
                    map,
                } = &m.probe
                {
                    let key = format!("{}|{}|{}", m.id, namespace, class);
                    if !wmi_started.contains_key(&key) {
                        wmi_started.insert(key, true);
                        spawn_wmi_event_probe(
                            shared.clone(),
                            m.id.clone(),
                            m.brand.clone(),
                            namespace.clone(),
                            class.clone(),
                            property.clone(),
                            map.clone(),
                        );
                    }
                }
            }
        }

        // Poll Registry & WindowsOverlay mods (prefer vendor Registry mod over generic WindowsOverlay).
        let mut polled: Option<(VendorPowerTier, String)> = None;
        for m in &active_mods {
            match &m.probe {
                ModProbe::Registry {
                    root,
                    path,
                    value,
                    map,
                } => {
                    if let Some(hit) = poll_registry_probe(*root, path, value, map) {
                        polled = Some((hit.0, format!("{} · {}", m.brand, hit.1)));
                        break;
                    }
                }
                ModProbe::WindowsOverlay => {
                    if polled.is_none() {
                        if let Some(hit) = poll_windows_overlay() {
                            polled = Some((hit.0, format!("Windows · {}", hit.1)));
                        }
                    }
                }
                ModProbe::WmiEvent { .. } => {}
            }
        }

        // Only overwrite from polling if no WmiEvent mod is enabled or if polling found a concrete state
        // and no WMI event has already reported a vendor-specific mode.
        let has_wmi = active_mods
            .iter()
            .any(|m| matches!(m.probe, ModProbe::WmiEvent { .. }));
        if let Some((tier, label)) = polled {
            if !has_wmi || shared.vendor_power_tier() == VendorPowerTier::Unknown {
                if shared.vendor_power_tier() != tier || shared.vendor_power_label() != label {
                    shared.set_vendor_power(tier, label);
                }
            }
        }

        std::thread::sleep(Duration::from_secs(2));
    }
}

fn poll_windows_overlay() -> Option<(VendorPowerTier, &'static str)> {
    let on_battery = crate::display::on_battery().unwrap_or(false);
    let value_name = if on_battery {
        "ActiveOverlayDcPowerScheme"
    } else {
        "ActiveOverlayAcPowerScheme"
    };
    let guid = read_reg_string(
        HKEY_LOCAL_MACHINE,
        r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes",
        value_name,
    )?;
    let norm = guid.trim().trim_matches(['{', '}']).to_ascii_lowercase();
    if norm == OVERLAY_BETTER_BATTERY {
        Some((VendorPowerTier::Eco, "最佳能效"))
    } else if norm == OVERLAY_BETTER_PERFORMANCE || norm == OVERLAY_BEST_PERFORMANCE {
        Some((VendorPowerTier::Performance, "最佳性能"))
    } else {
        Some((VendorPowerTier::Balanced, "平衡"))
    }
}

fn poll_registry_probe(
    root: RegRoot,
    path: &str,
    value: &str,
    map: &HashMap<String, ModeMapping>,
) -> Option<(VendorPowerTier, String)> {
    let hroot = match root {
        RegRoot::Hklm => HKEY_LOCAL_MACHINE,
        RegRoot::Hkcu => HKEY_CURRENT_USER,
    };
    let raw_val = read_reg_dword_or_string(hroot, path, value)?;
    let mapping = map.get(&raw_val).or_else(|| {
        map.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&raw_val))
            .map(|(_, v)| v)
    })?;
    Some((mapping.parsed_tier(), mapping.label.clone()))
}

fn spawn_wmi_event_probe(
    shared: Arc<Shared>,
    mod_id: String,
    brand: String,
    namespace: String,
    class: String,
    property: String,
    map: HashMap<String, ModeMapping>,
) {
    let _ = std::thread::Builder::new()
        .name(format!("mod-wmi-{mod_id}"))
        .spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            );
            loop {
                if let Err(err) = watch_wmi_once(
                    &shared,
                    &mod_id,
                    &brand,
                    &namespace,
                    &class,
                    &property,
                    &map,
                ) {
                    crate::log::line(&format!("mods({mod_id}): wmi stopped: {err}"));
                }
                std::thread::sleep(Duration::from_secs(5));
            }
            #[allow(unreachable_code)]
            CoUninitialize();
        });
}

unsafe fn watch_wmi_once(
    shared: &Arc<Shared>,
    mod_id: &str,
    brand: &str,
    namespace: &str,
    class: &str,
    property: &str,
    map: &HashMap<String, ModeMapping>,
) -> Result<(), String> {
    let locator: IWbemLocator =
        CoCreateInstance(&CLSID_WBEM_LOCATOR, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| e.to_string())?;
    let ns = BSTR::from(namespace);
    let services = locator
        .ConnectServer(&ns, &BSTR::new(), &BSTR::new(), &BSTR::new(), 0, &BSTR::new(), None)
        .map_err(|e| e.to_string())?;
    let _ = CoSetProxyBlanket(
        &services,
        RPC_C_AUTHN_WINNT,
        RPC_C_AUTHZ_NONE,
        None,
        RPC_C_AUTHN_LEVEL_CALL,
        RPC_C_IMP_LEVEL_IMPERSONATE,
        None,
        EOAC_NONE,
    );

    let query = BSTR::from(format!("SELECT * FROM {class}"));
    let enumerator = services
        .ExecNotificationQuery(
            &BSTR::from("WQL"),
            &query,
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        )
        .map_err(|e| e.to_string())?;

    crate::log::line(&format!("mods({mod_id}): subscribed to {namespace}\\{class}"));

    loop {
        let mut objects: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        let hr = enumerator.Next(5_000, &mut objects, &mut returned);
        if hr.is_err() {
            return Err(format!("Next failed: 0x{:08X}", hr.0 as u32));
        }
        if returned == 0 {
            continue;
        }
        let still_enabled = shared
            .config
            .read()
            .map(|c| c.mods.enabled_ids.iter().any(|id| id == mod_id))
            .unwrap_or(false);
        if !still_enabled {
            continue;
        }
        if let Some(obj) = objects[0].take() {
            if let Some(bytes) = read_wmi_bytes(&obj, property) {
                let hex: String = bytes.iter().map(|b| format!("{b:02X}")).collect();
                for (prefix, mapping) in map {
                    let norm_prefix: String = prefix
                        .chars()
                        .filter(|c| c.is_ascii_hexdigit())
                        .collect::<String>()
                        .to_ascii_uppercase();
                    if !norm_prefix.is_empty() && hex.starts_with(&norm_prefix) {
                        let label = format!("{brand} · {}", mapping.label);
                        crate::log::line(&format!("mods({mod_id}): matched {norm_prefix} -> {label}"));
                        shared.set_vendor_power(mapping.parsed_tier(), label);
                        break;
                    }
                }
            }
        }
    }
}

unsafe fn read_wmi_bytes(object: &IWbemClassObject, name: &str) -> Option<Vec<u8>> {
    let mut value = VARIANT::default();
    let prop = BSTR::from(name);
    object.Get(&prop, 0, &mut value, None, None).ok()?;
    let vt = value.Anonymous.Anonymous.vt.0;
    if vt != (VT_ARRAY.0 | VT_UI1.0) {
        let _ = VariantClear(&mut value);
        return None;
    }
    let array = value.Anonymous.Anonymous.Anonymous.parray;
    if array.is_null() {
        let _ = VariantClear(&mut value);
        return None;
    }
    let upper = SafeArrayGetUBound(array, 1).ok()?;
    if upper < 0 {
        let _ = VariantClear(&mut value);
        return None;
    }
    let len = (upper + 1) as usize;
    let mut ptr = std::ptr::null_mut();
    SafeArrayAccessData(array, &mut ptr).ok()?;
    let out = std::slice::from_raw_parts(ptr as *const u8, len).to_vec();
    let _ = SafeArrayUnaccessData(array);
    let _ = VariantClear(&mut value);
    Some(out)
}

fn read_reg_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    unsafe {
        let key_w = crate::win::wide(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(key_w.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let val_w = crate::win::wide(value_name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut buf = [0u16; 256];
        let mut bytes = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr() as *mut u8),
            Some(&mut bytes),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok || kind != REG_SZ {
            return None;
        }
        let units = (bytes as usize / 2).min(buf.len());
        let len = buf[..units].iter().position(|&c| c == 0).unwrap_or(units);
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn read_reg_dword_or_string(root: HKEY, subkey: &str, value_name: &str) -> Option<String> {
    unsafe {
        let key_w = crate::win::wide(subkey);
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(root, PCWSTR(key_w.as_ptr()), Some(0), KEY_READ, &mut hkey).is_err() {
            return None;
        }
        let val_w = crate::win::wide(value_name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut buf = [0u8; 512];
        let mut bytes = buf.len() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut kind),
            Some(buf.as_mut_ptr()),
            Some(&mut bytes),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if !ok {
            return None;
        }
        if kind == REG_DWORD && bytes >= 4 {
            let v = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
            Some(v.to_string())
        } else if kind == REG_SZ {
            let u16s: Vec<u16> = buf[..(bytes as usize) & !1]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let len = u16s.iter().position(|&c| c == 0).unwrap_or(u16s.len());
            Some(String::from_utf16_lossy(&u16s[..len]))
        } else {
            None
        }
    }
}
