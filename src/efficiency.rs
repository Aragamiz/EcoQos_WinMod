//! Background-process Windows 11 Efficiency Mode (EcoQoS) and universal
//! Intel/AMD P / E / LPE core scheduling with process-tree support.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use windows::core::{BOOL, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION, PROCESS_SET_LIMITED_INFORMATION,
    ProcessPowerThrottling, QueryFullProcessImageNameW, SetProcessInformation,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
};

use crate::config::{CoreBindMode, CoreGroup, CoreRule};
use crate::state::{Shared, VendorPowerTier};
use crate::topology::{self, CpuTopology};

#[link(name = "kernel32")]
extern "system" {
    fn SetProcessDefaultCpuSets(
        process: HANDLE,
        cpu_set_ids: *const u32,
        cpu_set_id_count: u32,
    ) -> i32;
    fn SetProcessAffinityMask(process: HANDLE, process_affinity_mask: usize) -> i32;
}

const SYSTEM_PROCESSES: &[&str] = &[
    "explorer",
    "dwm",
    "csrss",
    "winlogon",
    "wininit",
    "services",
    "lsass",
    "smss",
    "svchost",
    "taskhostw",
    "sihost",
    "ctfmon",
    "textinputhost",
    "startmenuexperiencehost",
    "searchhost",
    "searchexperiencehost",
    "shellexperiencehost",
    "runtimebroker",
    "applicationframehost",
    "systemsettings",
    "widgetservice",
    "widgets",
    "ecoqos_winmod",
    "mp14tools",
    "energystarx",
];

static THROTTLED: Mutex<Vec<u32>> = Mutex::new(Vec::new());

fn core_bound() -> &'static Mutex<HashMap<u32, (CoreGroup, CoreBindMode)>> {
    static BOUND: OnceLock<Mutex<HashMap<u32, (CoreGroup, CoreBindMode)>>> = OnceLock::new();
    BOUND.get_or_init(|| Mutex::new(HashMap::new()))
}

fn bg_core_bound() -> &'static Mutex<HashMap<u32, CoreGroup>> {
    static BG: OnceLock<Mutex<HashMap<u32, CoreGroup>>> = OnceLock::new();
    BG.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn spawn(shared: Arc<Shared>) {
    let spawned = std::thread::Builder::new()
        .name("efficiency-watch".to_string())
        .spawn(move || run(shared));
    if let Err(error) = spawned {
        crate::log::line(&format!("efficiency: thread spawn failed: {error}"));
    }
}

fn run(shared: Arc<Shared>) {
    let mut active = false;
    let mut eco_active = false;
    let mut prev_target_code: u8 = 0;
    loop {
        let (eff_cfg, topo_cfg) = match shared.config.read() {
            Ok(config) => (config.efficiency.clone(), config.topology.clone()),
            Err(_) => return,
        };

        std::thread::sleep(Duration::from_millis(eff_cfg.interval_ms as u64));

        if !eff_cfg.enabled {
            if active {
                active = false;
                eco_active = false;
                prev_target_code = 0;
                let restored = clear_throttled();
                crate::log::line(&format!("efficiency: stopped, restored {restored} process(es)"));
            }
            shared.set_efficiency_count(0);
            shared.set_eco_bg_target(0);
            shared.set_core_rule_count(0);
            continue;
        }

        let topo = topology::resolve_current(&topo_cfg);
        let (core_count, p_core_pids, all_rule_pids) = sweep_core_rules(&eff_cfg.core_rules, &topo);
        shared.set_core_rule_count(core_count);

        let on_battery = crate::display::on_battery().unwrap_or(false);
        let run_eco_now = eff_cfg.eco_qos_enabled && (on_battery || eff_cfg.eco_qos_on_ac);

        if run_eco_now {
            let vendor_eco = on_battery && shared.vendor_power_tier() == VendorPowerTier::Eco;
            let win_saver = crate::display::battery_saver_on().unwrap_or(false);
            let battery_pct = crate::display::battery_percent();
            let low_power_active = eff_cfg.prefer_lpe_for_background
                && evaluate_lpe_conditions(
                    eff_cfg.lpe_on_battery,
                    eff_cfg.lpe_on_battery_saver,
                    eff_cfg.lpe_on_dc_power_saving,
                    eff_cfg.lpe_on_battery_below,
                    eff_cfg.lpe_battery_threshold,
                    on_battery,
                    win_saver,
                    vendor_eco,
                    battery_pct,
                );

            let (target_group, target_code) = if low_power_active {
                match topo.low_power_group() {
                    Some(CoreGroup::Lpe) => (Some(CoreGroup::Lpe), 2u8),
                    Some(CoreGroup::E) => (Some(CoreGroup::E), 1u8),
                    _ => (None, 3u8),
                }
            } else if !topo.ids_for(CoreGroup::E).is_empty() {
                (Some(CoreGroup::E), 1u8)
            } else {
                (None, 3u8)
            };

            if target_code != prev_target_code {
                prev_target_code = target_code;
                let label = match target_code {
                    1 => "E cores",
                    2 => "LPE cores",
                    _ => "EcoQoS only",
                };
                crate::log::line(&format!(
                    "efficiency: background target -> {label} (battery={on_battery}, win_saver={win_saver}, vendor_eco={vendor_eco}, pct={battery_pct:?})"
                ));
            }

            let ignore: HashSet<String> = eff_cfg.ignore.iter().map(|n| key_of(n)).collect();
            let count = sweep_eco_qos(&ignore, &p_core_pids, &all_rule_pids, target_group, &topo);
            shared.set_efficiency_count(count);
            shared.set_eco_bg_target(target_code);
            eco_active = true;
        } else {
            if eco_active || prev_target_code != 0 {
                eco_active = false;
                prev_target_code = 0;
                let restored = clear_eco_qos_only(&all_rule_pids, topo.all_mask);
                crate::log::line(&format!(
                    "efficiency: background EcoQoS paused (enabled={}, battery={on_battery}, on_ac={}), restored {restored} process(es)",
                    eff_cfg.eco_qos_enabled, eff_cfg.eco_qos_on_ac
                ));
            }
            shared.set_efficiency_count(0);
            shared.set_eco_bg_target(0);
        }

        if !active {
            active = true;
            crate::log::line(&format!("efficiency: watching processes ({})", topo.summary()));
        }
    }
}

struct ProcEntry {
    pid: u32,
    parent_pid: u32,
    key: String,
    display_name: String,
}

fn snapshot_processes() -> Vec<ProcEntry> {
    let mut list = Vec::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return list;
        };
        if snapshot == INVALID_HANDLE_VALUE {
            return list;
        }
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                if entry.th32ProcessID != 0 && !name.is_empty() {
                    let key = key_of(&name);
                    list.push(ProcEntry {
                        pid: entry.th32ProcessID,
                        parent_pid: entry.th32ParentProcessID,
                        key,
                        display_name: name,
                    });
                }
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snapshot);
    }
    list
}

#[derive(Clone, Debug)]
pub struct RunningApp {
    pub exe_name: String,
    pub window_title: Option<String>,
    pub proc_count: usize,
    pub cpu_percent: f32,
    pub has_window: bool,
}

pub fn sample_running_apps() -> Vec<RunningApp> {
    let procs = snapshot_processes();
    let window_titles = visible_window_titles();

    let mut t1: HashMap<u32, u64> = HashMap::with_capacity(procs.len());
    for p in &procs {
        if SYSTEM_PROCESSES.contains(&p.key.as_str()) {
            continue;
        }
        if let Some(cpu) = process_cpu_time_100ns(p.pid) {
            t1.insert(p.pid, cpu);
        }
    }

    let start = std::time::Instant::now();
    std::thread::sleep(Duration::from_millis(250));
    let elapsed_100ns = (start.elapsed().as_nanos() / 100).max(1) as f64;
    let logical_cpus = topology::raw_cpu_sets().len().max(1) as f64;

    struct GroupAcc {
        exe_name: String,
        window_title: Option<String>,
        proc_count: usize,
        cpu_delta_100ns: u64,
        has_window: bool,
    }

    let mut groups: HashMap<String, GroupAcc> = HashMap::new();
    for p in &procs {
        if SYSTEM_PROCESSES.contains(&p.key.as_str()) {
            continue;
        }
        let delta = match (t1.get(&p.pid), process_cpu_time_100ns(p.pid)) {
            (Some(&a), Some(b)) => b.saturating_sub(a),
            _ => 0,
        };
        let win_title = window_titles.get(&p.pid).cloned();
        let entry = groups.entry(p.key.clone()).or_insert_with(|| GroupAcc {
            exe_name: p.display_name.clone(),
            window_title: None,
            proc_count: 0,
            cpu_delta_100ns: 0,
            has_window: false,
        });
        entry.proc_count += 1;
        entry.cpu_delta_100ns = entry.cpu_delta_100ns.saturating_add(delta);
        if let Some(title) = win_title {
            entry.has_window = true;
            if entry.window_title.is_none() {
                entry.window_title = Some(title);
            }
        }
    }

    let mut apps: Vec<RunningApp> = groups
        .into_values()
        .map(|g| {
            let pct = ((g.cpu_delta_100ns as f64) / (elapsed_100ns * logical_cpus) * 100.0)
                .clamp(0.0, 100.0) as f32;
            RunningApp {
                exe_name: g.exe_name,
                window_title: g.window_title,
                proc_count: g.proc_count,
                cpu_percent: pct,
                has_window: g.has_window,
            }
        })
        .collect();

    apps.sort_by(|a, b| {
        b.cpu_percent
            .partial_cmp(&a.cpu_percent)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.has_window.cmp(&a.has_window))
            .then_with(|| b.proc_count.cmp(&a.proc_count))
            .then_with(|| a.exe_name.to_ascii_lowercase().cmp(&b.exe_name.to_ascii_lowercase()))
    });
    apps
}

fn process_cpu_time_100ns(pid: u32) -> Option<u64> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok = GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user).is_ok();
        let _ = CloseHandle(handle);
        if !ok {
            return None;
        }
        let k = ((kernel.dwHighDateTime as u64) << 32) | (kernel.dwLowDateTime as u64);
        let u = ((user.dwHighDateTime as u64) << 32) | (user.dwLowDateTime as u64);
        Some(k.saturating_add(u))
    }
}

fn visible_window_titles() -> HashMap<u32, String> {
    let mut map: HashMap<u32, String> = HashMap::new();
    unsafe {
        let _ = EnumWindows(
            Some(collect_window_title),
            LPARAM((&mut map as *mut HashMap<u32, String>) as isize),
        );
    }
    map
}

unsafe extern "system" fn collect_window_title(window: HWND, lparam: LPARAM) -> BOOL {
    let map = unsafe { &mut *(lparam.0 as *mut HashMap<u32, String>) };
    if unsafe { IsWindowVisible(window).as_bool() } {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != 0 && !map.contains_key(&pid) {
            let mut buf = [0u16; 128];
            let len = unsafe { GetWindowTextW(window, &mut buf) };
            if len > 0 {
                let raw = String::from_utf16_lossy(&buf[..len as usize]);
                let trimmed = raw.trim();
                if !trimmed.is_empty() {
                    let short: String = trimmed.chars().take(28).collect();
                    map.insert(pid, short);
                }
            }
        }
    }
    BOOL(1)
}

fn sweep_core_rules(rules: &[CoreRule], topo: &CpuTopology) -> (usize, HashSet<u32>, HashSet<u32>) {
    let active_rules: Vec<&CoreRule> = rules
        .iter()
        .filter(|r| r.enabled && !r.process.trim().is_empty())
        .collect();

    if active_rules.is_empty() {
        clear_explicit_core_rules(topo.all_mask);
        return (0, HashSet::new(), HashSet::new());
    }

    let procs = snapshot_processes();
    let mut children_map: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut pid_key: HashMap<u32, &str> = HashMap::with_capacity(procs.len());
    for p in &procs {
        children_map.entry(p.parent_pid).or_default().push(p.pid);
        pid_key.insert(p.pid, p.key.as_str());
    }

    let mut desired: HashMap<u32, (CoreGroup, CoreBindMode)> = HashMap::new();
    let mut p_exempt: HashSet<u32> = HashSet::new();

    for rule in active_rules {
        let target_key = key_of(&rule.process);
        if target_key.is_empty() || SYSTEM_PROCESSES.contains(&target_key.as_str()) {
            continue;
        }
        let mut queue: VecDeque<u32> = procs
            .iter()
            .filter(|p| p.key == target_key)
            .map(|p| p.pid)
            .collect();
        let mut visited: HashSet<u32> = HashSet::new();
        while let Some(pid) = queue.pop_front() {
            if !visited.insert(pid) {
                continue;
            }
            if let Some(k) = pid_key.get(&pid) {
                if SYSTEM_PROCESSES.contains(k) {
                    continue;
                }
            }
            desired.insert(pid, (rule.cores, rule.mode));
            if matches!(rule.cores, CoreGroup::P | CoreGroup::PE) {
                p_exempt.insert(pid);
            }
            if rule.include_children {
                if let Some(kids) = children_map.get(&pid) {
                    for &kid in kids {
                        if !visited.contains(&kid) {
                            queue.push_back(kid);
                        }
                    }
                }
            }
        }
    }

    let mut next_bound: HashMap<u32, (CoreGroup, CoreBindMode)> = HashMap::new();
    if let Ok(mut guard) = core_bound().lock() {
        for (&pid, &(group, mode)) in &desired {
            if guard.get(&pid) == Some(&(group, mode)) {
                next_bound.insert(pid, (group, mode));
                continue;
            }
            if let Some(&(_, prev_mode)) = guard.get(&pid) {
                if prev_mode != mode {
                    restore_core_binding(pid, prev_mode, topo.all_mask);
                }
            }
            if apply_core_binding(pid, group, mode, topo) {
                next_bound.insert(pid, (group, mode));
            }
        }
        for (&pid, &(_, prev_mode)) in guard.iter() {
            if !next_bound.contains_key(&pid) {
                restore_core_binding(pid, prev_mode, topo.all_mask);
            }
        }
        let all_rule_pids: HashSet<u32> = next_bound.keys().copied().collect();
        let count = next_bound.len();
        *guard = next_bound;
        (count, p_exempt, all_rule_pids)
    } else {
        (0, p_exempt, HashSet::new())
    }
}

fn apply_core_binding(pid: u32, group: CoreGroup, mode: CoreBindMode, topo: &CpuTopology) -> bool {
    match mode {
        CoreBindMode::Prefer => {
            let ids = topo.ids_for(group);
            if ids.is_empty() {
                return false;
            }
            unsafe {
                let Ok(handle) = OpenProcess(PROCESS_SET_LIMITED_INFORMATION, false, pid) else {
                    return false;
                };
                let ok = SetProcessDefaultCpuSets(handle, ids.as_ptr(), ids.len() as u32) != 0;
                let _ = CloseHandle(handle);
                ok
            }
        }
        CoreBindMode::Pin => {
            let mask = topo.mask_for(group);
            if mask == 0 {
                return false;
            }
            unsafe {
                let Ok(handle) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) else {
                    return false;
                };
                let ok = SetProcessAffinityMask(handle, mask) != 0;
                let _ = CloseHandle(handle);
                ok
            }
        }
    }
}

fn restore_core_binding(pid: u32, prev_mode: CoreBindMode, all_mask: usize) {
    match prev_mode {
        CoreBindMode::Prefer => unsafe {
            if let Ok(handle) = OpenProcess(PROCESS_SET_LIMITED_INFORMATION, false, pid) {
                let _ = SetProcessDefaultCpuSets(handle, std::ptr::null(), 0);
                let _ = CloseHandle(handle);
            }
        },
        CoreBindMode::Pin => {
            if all_mask == 0 {
                return;
            }
            unsafe {
                if let Ok(handle) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) {
                    let _ = SetProcessAffinityMask(handle, all_mask);
                    let _ = CloseHandle(handle);
                }
            }
        }
    }
}

fn clear_explicit_core_rules(all_mask: usize) -> usize {
    let mut restored = 0;
    if let Ok(mut guard) = core_bound().lock() {
        for (pid, (_, prev_mode)) in guard.drain() {
            restore_core_binding(pid, prev_mode, all_mask);
            restored += 1;
        }
    }
    restored
}

fn clear_core_bound(all_mask: usize) -> usize {
    let mut restored = clear_explicit_core_rules(all_mask);
    if let Ok(mut bg) = bg_core_bound().lock() {
        for (pid, _) in bg.drain() {
            restore_core_binding(pid, CoreBindMode::Prefer, all_mask);
            restored += 1;
        }
    }
    restored
}

fn sweep_eco_qos(
    ignore: &HashSet<String>,
    p_exempt: &HashSet<u32>,
    all_rule_pids: &HashSet<u32>,
    target_group: Option<CoreGroup>,
    topo: &CpuTopology,
) -> usize {
    let foreground = foreground_pid();
    let mut wanted: Vec<u32> = Vec::new();

    for pid in window_processes() {
        if Some(pid) == foreground || p_exempt.contains(&pid) {
            continue;
        }
        let Some(name) = process_name(pid) else {
            continue;
        };
        let key = key_of(&name);
        if ignore.contains(&key) || SYSTEM_PROCESSES.contains(&key.as_str()) {
            continue;
        }
        wanted.push(pid);
    }

    let mut applied = Vec::new();
    for pid in &wanted {
        if set_throttle(*pid, true) {
            applied.push(*pid);
        }
    }

    if let Ok(mut bg) = bg_core_bound().lock() {
        let mut next_bg: HashMap<u32, CoreGroup> = HashMap::new();
        if let Some(group) = target_group {
            for &pid in &applied {
                if all_rule_pids.contains(&pid) {
                    continue;
                }
                if bg.get(&pid) == Some(&group)
                    || apply_core_binding(pid, group, CoreBindMode::Prefer, topo)
                {
                    next_bg.insert(pid, group);
                }
            }
        }
        for (&pid, _) in bg.iter() {
            if !next_bg.contains_key(&pid) && !all_rule_pids.contains(&pid) {
                restore_core_binding(pid, CoreBindMode::Prefer, topo.all_mask);
            }
        }
        *bg = next_bg;
    }

    if let Ok(mut throttled) = THROTTLED.lock() {
        let previous = std::mem::replace(&mut *throttled, applied);
        for pid in previous {
            if !throttled.contains(&pid) {
                set_throttle(pid, false);
            }
        }
        throttled.len()
    } else {
        wanted.len()
    }
}

fn clear_eco_qos_only(all_rule_pids: &HashSet<u32>, all_mask: usize) -> usize {
    let mut restored = 0;
    if let Ok(mut bg) = bg_core_bound().lock() {
        for (pid, _) in bg.drain() {
            if !all_rule_pids.contains(&pid) {
                restore_core_binding(pid, CoreBindMode::Prefer, all_mask);
            }
            restored += 1;
        }
    }
    if let Ok(mut throttled) = THROTTLED.lock() {
        for pid in throttled.drain(..) {
            set_throttle(pid, false);
            restored += 1;
        }
    }
    restored
}

pub fn clear_throttled() -> usize {
    let all_mask = topology::resolve_current(&crate::config::TopologyConfig::default()).all_mask;
    let mut restored = clear_core_bound(all_mask);
    if let Ok(mut throttled) = THROTTLED.lock() {
        for pid in throttled.drain(..) {
            set_throttle(pid, false);
            restored += 1;
        }
    }
    restored
}

fn set_throttle(pid: u32, on: bool) -> bool {
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_SET_INFORMATION, false, pid) else {
            return false;
        };
        let state = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: if on {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
            StateMask: if on {
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED
            } else {
                0
            },
        };
        let result = SetProcessInformation(
            handle,
            ProcessPowerThrottling,
            &state as *const PROCESS_POWER_THROTTLING_STATE as *const core::ffi::c_void,
            std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        );
        let _ = CloseHandle(handle);
        result.is_ok()
    }
}

fn foreground_pid() -> Option<u32> {
    let window = unsafe { GetForegroundWindow() };
    if window.0.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

fn window_processes() -> Vec<u32> {
    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(collect_window_pid),
            LPARAM((&mut pids as *mut Vec<u32>) as isize),
        );
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

unsafe extern "system" fn collect_window_pid(window: HWND, lparam: LPARAM) -> BOOL {
    let pids = unsafe { &mut *(lparam.0 as *mut Vec<u32>) };
    if unsafe { IsWindowVisible(window).as_bool() } {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
        if pid != 0 {
            pids.push(pid);
        }
    }
    BOOL(1)
}

fn process_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 512];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        let path = String::from_utf16_lossy(&buffer[..length as usize]);
        let name = path.rsplit(['\\', '/']).next()?;
        (!name.is_empty()).then(|| name.to_string())
    }
}

fn key_of(name: &str) -> String {
    let lower = name.trim().to_ascii_lowercase();
    lower
        .strip_suffix(".exe")
        .map(str::to_string)
        .unwrap_or(lower)
}

#[allow(clippy::too_many_arguments)]
fn evaluate_lpe_conditions(
    on_battery_cond: bool,
    on_saver_cond: bool,
    on_dc_saving_cond: bool,
    on_below_cond: bool,
    threshold: u8,
    is_on_battery: bool,
    is_saver_on: bool,
    is_vendor_eco: bool,
    battery_pct: Option<u8>,
) -> bool {
    if !is_on_battery {
        return false;
    }
    let mut results = Vec::with_capacity(4);
    if on_battery_cond {
        results.push(true);
    }
    if on_saver_cond {
        results.push(is_saver_on);
    }
    if on_dc_saving_cond {
        results.push(is_vendor_eco);
    }
    if on_below_cond {
        results.push(battery_pct.map(|p| p <= threshold).unwrap_or(false));
    }
    if results.is_empty() {
        return true;
    }
    results.into_iter().any(|v| v)
}
