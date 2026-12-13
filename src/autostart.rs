//! Start-with-Windows registration via a single `HKCU\...\Run` value.

use windows::core::PCWSTR;
use windows::Win32::System::Registry::{
    RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_SZ,
};

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE_NAME: &str = "EcoQoS_WinMod";

pub fn is_enabled() -> bool {
    unsafe {
        let Some(key) = open_run_key(KEY_QUERY_VALUE) else {
            return false;
        };
        let name = crate::win::wide(VALUE_NAME);
        let ok = RegQueryValueExW(key, PCWSTR(name.as_ptr()), None, None, None, None).is_ok();
        let _ = RegCloseKey(key);
        ok
    }
}

pub fn sync(enabled: bool) {
    if let Err(err) = set_enabled(enabled) {
        crate::log::line(&format!("autostart: sync failed: {err}"));
    }
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    unsafe {
        let key = open_run_key(KEY_SET_VALUE).ok_or_else(|| "无法打开开机自启注册表项".to_string())?;
        let name = crate::win::wide(VALUE_NAME);
        let res = if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let command = format!("\"{}\"", exe.display());
            let data = crate::win::wide(&command);
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
            RegSetValueExW(key, PCWSTR(name.as_ptr()), Some(0), REG_SZ, Some(bytes))
                .ok()
                .map_err(|e| e.to_string())
        } else {
            let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
            Ok(())
        };
        let _ = RegCloseKey(key);
        res
    }
}

unsafe fn open_run_key(access: windows::Win32::System::Registry::REG_SAM_FLAGS) -> Option<HKEY> {
    let subkey = crate::win::wide(RUN_KEY);
    let mut handle = HKEY::default();
    RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(subkey.as_ptr()), Some(0), access, &mut handle)
        .ok()
        .ok()
        .map(|()| handle)
}
