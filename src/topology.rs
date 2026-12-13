//! Universal Intel & AMD CPU topology detection with optional manual P/E/LPE
//! core classification override.
//!
//! Uses `GetSystemCpuSetInformation` (pure user-mode Win32 API) to inspect
//! `EfficiencyClass`, `LastLevelCacheIndex` (LLC / CCX), `CoreIndex` (SMT),
//! and `SchedulingClass` (AMD CPPC preferred-core rank).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::c_void;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Registry::{
    RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    REG_VALUE_TYPE,
};

use crate::config::CoreGroup;

#[link(name = "kernel32")]
extern "system" {
    fn GetSystemCpuSetInformation(
        information: *mut c_void,
        buffer_length: u32,
        returned_length: *mut u32,
        process: HANDLE,
        flags: u32,
    ) -> i32;
}

/// Logical tier assigned to a CPU core.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum CoreTier {
    P,
    E,
    Lpe,
}

impl CoreTier {
    pub fn label(self) -> &'static str {
        match self {
            CoreTier::P => "P 核",
            CoreTier::E => "E 核",
            CoreTier::Lpe => "LPE 核",
        }
    }
}

/// Raw per-logical-processor record from `GetSystemCpuSetInformation`.
#[derive(Clone, Copy, Debug)]
pub struct RawCpuSet {
    pub id: u32,
    pub logical_index: u8,
    pub core_index: u8,
    pub llc_index: u8,
    pub efficiency_class: u8,
    pub scheduling_class: u8,
}

/// Grouped physical-core summary for the UI topology editor.
#[derive(Clone, Debug)]
pub struct PhysicalCoreView {
    pub core_index: u8,
    pub logical_indices: Vec<u8>,
    pub llc_index: u8,
    pub efficiency_class: u8,
    #[allow(dead_code)]
    pub scheduling_class: u8,
    pub auto_tier: CoreTier,
    pub effective_tier: CoreTier,
}

/// Resolved P / E / LPE topology (after applying any manual overrides).
#[derive(Clone, Debug, Default)]
pub struct CpuTopology {
    pub cpu_brand: String,
    pub cpu_vendor: String,
    pub p_ids: Vec<u32>,
    pub p_lps: Vec<u8>,
    pub e_ids: Vec<u32>,
    pub e_lps: Vec<u8>,
    pub lpe_ids: Vec<u32>,
    pub lpe_lps: Vec<u8>,
    pub all_mask: usize,
    pub cores: Vec<PhysicalCoreView>,
}

impl CpuTopology {
    /// Classify `raw` sets automatically, then apply optional manual overrides
    /// (keyed by `core_index` so SMT sibling threads always stay together).
    pub fn resolve(
        raw: &[RawCpuSet],
        manual_override: bool,
        overrides: &HashMap<u8, CoreTier>,
        cpu_brand: String,
        cpu_vendor: String,
    ) -> Self {
        let mut topo = Self {
            cpu_brand,
            cpu_vendor,
            ..Self::default()
        };
        if raw.is_empty() {
            return topo;
        }

        let auto_tiers = classify_auto(raw);

        let mut phys_map: BTreeMap<u8, PhysicalCoreView> = BTreeMap::new();
        for s in raw {
            if (s.logical_index as usize) < (usize::BITS as usize) {
                topo.all_mask |= 1usize << s.logical_index;
            }
            let auto_tier = auto_tiers
                .get(&s.logical_index)
                .copied()
                .unwrap_or(CoreTier::P);
            let effective_tier = if manual_override {
                overrides.get(&s.core_index).copied().unwrap_or(auto_tier)
            } else {
                auto_tier
            };

            match effective_tier {
                CoreTier::P => {
                    topo.p_ids.push(s.id);
                    topo.p_lps.push(s.logical_index);
                }
                CoreTier::E => {
                    topo.e_ids.push(s.id);
                    topo.e_lps.push(s.logical_index);
                }
                CoreTier::Lpe => {
                    topo.lpe_ids.push(s.id);
                    topo.lpe_lps.push(s.logical_index);
                }
            }

            let entry = phys_map.entry(s.core_index).or_insert_with(|| PhysicalCoreView {
                core_index: s.core_index,
                logical_indices: Vec::new(),
                llc_index: s.llc_index,
                efficiency_class: s.efficiency_class,
                scheduling_class: s.scheduling_class,
                auto_tier,
                effective_tier,
            });
            entry.logical_indices.push(s.logical_index);
        }

        topo.cores = phys_map.into_values().collect();
        topo
    }

    /// Best low-power core group for background processes: prefers `Lpe` if
    /// present, otherwise gracefully falls back to `E` (e.g. AMD Zen+Zen-c or
    /// Intel 12th–14th gen).
    pub fn low_power_group(&self) -> Option<CoreGroup> {
        if !self.lpe_ids.is_empty() {
            Some(CoreGroup::Lpe)
        } else if !self.e_ids.is_empty() {
            Some(CoreGroup::E)
        } else {
            None
        }
    }

    pub fn ids_for(&self, group: CoreGroup) -> Vec<u32> {
        let mut out = Vec::new();
        match group {
            CoreGroup::P => out.extend_from_slice(&self.p_ids),
            CoreGroup::E => out.extend_from_slice(&self.e_ids),
            CoreGroup::Lpe => out.extend_from_slice(&self.lpe_ids),
            CoreGroup::PE => {
                out.extend_from_slice(&self.p_ids);
                out.extend_from_slice(&self.e_ids);
            }
            CoreGroup::ELpe => {
                out.extend_from_slice(&self.e_ids);
                out.extend_from_slice(&self.lpe_ids);
            }
        }
        out
    }

    pub fn mask_for(&self, group: CoreGroup) -> usize {
        let mut mask = 0usize;
        let add = |mask: &mut usize, lps: &[u8]| {
            for &lp in lps {
                if (lp as usize) < (usize::BITS as usize) {
                    *mask |= 1usize << lp;
                }
            }
        };
        match group {
            CoreGroup::P => add(&mut mask, &self.p_lps),
            CoreGroup::E => add(&mut mask, &self.e_lps),
            CoreGroup::Lpe => add(&mut mask, &self.lpe_lps),
            CoreGroup::PE => {
                add(&mut mask, &self.p_lps);
                add(&mut mask, &self.e_lps);
            }
            CoreGroup::ELpe => {
                add(&mut mask, &self.e_lps);
                add(&mut mask, &self.lpe_lps);
            }
        }
        mask
    }

    pub fn summary(&self) -> String {
        let fmt = |label: &str, lps: &[u8]| -> Option<String> {
            if lps.is_empty() {
                return None;
            }
            let first = lps.first().copied().unwrap_or(0);
            let last = lps.last().copied().unwrap_or(0);
            Some(format!("{label} {} 线程 ({first}-{last})", lps.len()))
        };
        let parts: Vec<String> = [
            fmt("P 核", &self.p_lps),
            fmt("E 核", &self.e_lps),
            fmt("LPE 核", &self.lpe_lps),
        ]
        .into_iter()
        .flatten()
        .collect();

        if parts.is_empty() {
            "未能探测到核心拓扑".to_string()
        } else {
            parts.join("   ·   ")
        }
    }
}

/// Automatic Intel/AMD hybrid classification from raw Windows CPU sets.
fn classify_auto(sets: &[RawCpuSet]) -> HashMap<u8, CoreTier> {
    let mut out = HashMap::with_capacity(sets.len());
    if sets.is_empty() {
        return out;
    }

    let mut effs: Vec<u8> = sets.iter().map(|s| s.efficiency_class).collect();
    effs.sort_unstable();
    effs.dedup();

    if effs.len() >= 3 {
        let max_eff = *effs.last().unwrap();
        let min_eff = effs[0];
        for s in sets {
            let tier = if s.efficiency_class == max_eff {
                CoreTier::P
            } else if s.efficiency_class == min_eff {
                CoreTier::Lpe
            } else {
                CoreTier::E
            };
            out.insert(s.logical_index, tier);
        }
    } else if effs.len() == 2 {
        // Two EfficiencyClass levels:
        // - Intel Meteor/Arrow/Panther Lake: P & E share main L3 LLC, while LPE
        //   cores sit on a separate SoC-tile LLC.
        // - Intel 12/13/14th gen or AMD Strix Point / Phoenix 2 (Zen + Zen-c):
        //   higher EfficiencyClass = P, lower = E (even if on a separate CCX LLC
        //   when NO lower-class core shares the P-core LLC).
        let max_eff = effs[1];
        let p_llcs: HashSet<u8> = sets
            .iter()
            .filter(|s| s.efficiency_class == max_eff)
            .map(|s| s.llc_index)
            .collect();
        let any_low_shares_p_llc = sets
            .iter()
            .any(|s| s.efficiency_class != max_eff && p_llcs.contains(&s.llc_index));

        for s in sets {
            let tier = if s.efficiency_class == max_eff {
                CoreTier::P
            } else if any_low_shares_p_llc {
                if p_llcs.contains(&s.llc_index) {
                    CoreTier::E
                } else {
                    CoreTier::Lpe
                }
            } else {
                CoreTier::E
            };
            out.insert(s.logical_index, tier);
        }
    } else {
        // Homogeneous CPU: all cores start as P (users can manually split in UI).
        for s in sets {
            out.insert(s.logical_index, CoreTier::P);
        }
    }

    out
}

/// Cached hardware CPU sets & CPU identity (immutable for the OS session).
pub fn raw_cpu_sets() -> &'static [RawCpuSet] {
    static RAW: OnceLock<Vec<RawCpuSet>> = OnceLock::new();
    RAW.get_or_init(query_cpu_sets)
}

pub fn cpu_identity() -> &'static (String, String) {
    static ID: OnceLock<(String, String)> = OnceLock::new();
    ID.get_or_init(|| {
        let brand = read_cpu_reg("ProcessorNameString")
            .unwrap_or_else(|| "Unknown CPU".to_string())
            .trim()
            .to_string();
        let vendor = read_cpu_reg("VendorIdentifier")
            .unwrap_or_else(|| "Unknown".to_string())
            .trim()
            .to_string();
        (brand, vendor)
    })
}

/// Resolve the live topology with the user's current `TopologyConfig`.
pub fn resolve_current(cfg: &crate::config::TopologyConfig) -> CpuTopology {
    let (brand, vendor) = cpu_identity();
    CpuTopology::resolve(
        raw_cpu_sets(),
        cfg.manual_override,
        &cfg.core_tiers,
        brand.clone(),
        vendor.clone(),
    )
}

fn query_cpu_sets() -> Vec<RawCpuSet> {
    let mut len: u32 = 0;
    unsafe {
        let _ = GetSystemCpuSetInformation(
            std::ptr::null_mut(),
            0,
            &mut len,
            HANDLE::default(),
            0,
        );
    }
    if len == 0 {
        return Vec::new();
    }

    let mut buf = vec![0u8; len as usize];
    let ok = unsafe {
        GetSystemCpuSetInformation(
            buf.as_mut_ptr() as *mut c_void,
            len,
            &mut len,
            HANDLE::default(),
            0,
        )
    };
    if ok == 0 {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut off: usize = 0;
    let total = (len as usize).min(buf.len());
    while off + 24 <= total {
        let size = u32::from_ne_bytes(buf[off..off + 4].try_into().unwrap_or([0; 4])) as usize;
        if size == 0 || off + size > total {
            break;
        }
        let info_type = u32::from_ne_bytes(buf[off + 4..off + 8].try_into().unwrap_or([0; 4]));
        if info_type == 0 {
            let id = u32::from_ne_bytes(buf[off + 8..off + 12].try_into().unwrap_or([0; 4]));
            let logical_index = buf[off + 14];
            let core_index = buf[off + 15];
            let llc_index = buf[off + 16];
            let efficiency_class = buf[off + 18];
            let scheduling_class = buf[off + 20];
            out.push(RawCpuSet {
                id,
                logical_index,
                core_index,
                llc_index,
                efficiency_class,
                scheduling_class,
            });
        }
        off += size;
    }
    out
}

fn read_cpu_reg(value_name: &str) -> Option<String> {
    unsafe {
        let subkey = crate::win::wide(r"HARDWARE\DESCRIPTION\System\CentralProcessor\0");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_LOCAL_MACHINE,
            PCWSTR(subkey.as_ptr()),
            Some(0),
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return None;
        }
        let name_w = crate::win::wide(value_name);
        let mut kind = REG_VALUE_TYPE(0);
        let mut buf = [0u16; 256];
        let mut bytes = (buf.len() * 2) as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name_w.as_ptr()),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_intel_panther_lake_4p_8e_4lpe() {
        let mut raw = Vec::new();
        for i in 0..4u8 {
            raw.push(RawCpuSet { id: 256 + i as u32, logical_index: i, core_index: i, llc_index: 0, efficiency_class: 1, scheduling_class: 1 });
        }
        for i in 4..12u8 {
            raw.push(RawCpuSet { id: 256 + i as u32, logical_index: i, core_index: i, llc_index: 0, efficiency_class: 0, scheduling_class: 0 });
        }
        for i in 12..16u8 {
            raw.push(RawCpuSet { id: 256 + i as u32, logical_index: i, core_index: i, llc_index: 12, efficiency_class: 0, scheduling_class: 0 });
        }

        let topo = CpuTopology::resolve(&raw, false, &HashMap::new(), "Intel".into(), "GenuineIntel".into());
        assert_eq!(topo.p_lps, vec![0, 1, 2, 3]);
        assert_eq!(topo.e_lps, vec![4, 5, 6, 7, 8, 9, 10, 11]);
        assert_eq!(topo.lpe_lps, vec![12, 13, 14, 15]);
        assert_eq!(topo.low_power_group(), Some(CoreGroup::Lpe));
    }

    #[test]
    fn classifies_amd_strix_point_zen5_plus_zen5c_with_e_fallback() {
        // 4 Zen5 cores (8 threads, CCX 0, eff=1) + 8 Zen5c cores (16 threads, CCX 1, eff=0)
        let mut raw = Vec::new();
        for c in 0..4u8 {
            for t in 0..2u8 {
                let lp = c * 2 + t;
                raw.push(RawCpuSet { id: 256 + lp as u32, logical_index: lp, core_index: c, llc_index: 0, efficiency_class: 1, scheduling_class: 2 });
            }
        }
        for c in 4..12u8 {
            for t in 0..2u8 {
                let lp = c * 2 + t;
                raw.push(RawCpuSet { id: 256 + lp as u32, logical_index: lp, core_index: c, llc_index: 1, efficiency_class: 0, scheduling_class: 1 });
            }
        }

        let topo = CpuTopology::resolve(&raw, false, &HashMap::new(), "AMD Ryzen AI".into(), "AuthenticAMD".into());
        assert_eq!(topo.p_lps.len(), 8);
        assert_eq!(topo.e_lps.len(), 16);
        assert!(topo.lpe_lps.is_empty());
        assert_eq!(topo.low_power_group(), Some(CoreGroup::E));
    }

    #[test]
    fn manual_override_splits_homogeneous_cpu_by_core_index() {
        let mut raw = Vec::new();
        for c in 0..4u8 {
            for t in 0..2u8 {
                let lp = c * 2 + t;
                raw.push(RawCpuSet { id: 256 + lp as u32, logical_index: lp, core_index: c, llc_index: 0, efficiency_class: 0, scheduling_class: 0 });
            }
        }
        let mut overrides = HashMap::new();
        overrides.insert(2, CoreTier::E);
        overrides.insert(3, CoreTier::Lpe);

        let topo = CpuTopology::resolve(&raw, true, &overrides, "Homogeneous".into(), "AuthenticAMD".into());
        assert_eq!(topo.p_lps, vec![0, 1, 2, 3]);
        assert_eq!(topo.e_lps, vec![4, 5]);
        assert_eq!(topo.lpe_lps, vec![6, 7]);
        assert_eq!(topo.low_power_group(), Some(CoreGroup::Lpe));
    }
}
