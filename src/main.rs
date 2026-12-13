//! EcoQoS WinMod - universal no-admin Windows hybrid-core scheduler,
//! dynamic display switcher, and pluggable vendor power-mode mod platform.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod config;
mod console;
mod display;
mod efficiency;
mod icon;
mod log;
mod mods;
mod notice;
mod osd;
mod profiles;
mod state;
mod topology;
mod tray;
mod ui;
mod updater;
mod win;

use std::sync::Arc;
use std::time::Duration;

use windows::core::PCWSTR;
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};

const CONFIG_POLL_INTERVAL: Duration = Duration::from_millis(1500);

fn main() {
    if already_running() {
        log::line("another instance of EcoQoS WinMod is already running; exiting");
        return;
    }

    let preview = config::startup_preview();
    console::sync(preview.console());
    log::set_directory(&preview.log_directory());

    log::line(&format!(
        "ecoqos_winmod {} starting",
        env!("CARGO_PKG_VERSION")
    ));

    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }

    let config = config::load();
    autostart::sync(config.start_with_windows);
    if !config::config_path().exists() {
        if let Err(err) = config::save(&config) {
            log::line(&format!("could not write default config: {err}"));
        }
    }

    let shared = state::Shared::new(config);
    if let Ok(text) = std::fs::read_to_string(config::config_path()) {
        if let Ok(mut applied) = shared.config_text.lock() {
            *applied = text;
        }
    }

    tray::spawn(shared.clone());
    profiles::spawn(shared.clone());
    mods::spawn(shared.clone());
    efficiency::spawn(shared.clone());
    start_config_watcher(shared.clone());

    log::line("opening settings window");
    if let Err(error) = ui::run(shared.clone()) {
        log::line(&format!("settings window ended with error: {error}"));
    }

    let restored = efficiency::clear_throttled();
    log::line(&format!(
        "ecoqos_winmod exiting (restored {restored} managed process(es))"
    ));
}

pub fn apply_log_settings(shared: &Arc<state::Shared>) {
    let (console, directory) = match shared.config.read() {
        Ok(config) => (config.log.console, config.log.resolved_directory()),
        Err(_) => return,
    };
    console::sync(console);
    log::set_directory(&directory);
}

fn already_running() -> bool {
    let name = win::wide("EcoQoSWinMod.SingleInstance");
    match unsafe { CreateMutexW(None, true, PCWSTR(name.as_ptr())) } {
        Ok(handle) => {
            let existing = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
            if !existing {
                std::mem::forget(handle);
            }
            existing
        }
        Err(_) => false,
    }
}

fn start_config_watcher(shared: Arc<state::Shared>) {
    let _ = std::thread::Builder::new()
        .name("config-watch".to_string())
        .spawn(move || loop {
            std::thread::sleep(CONFIG_POLL_INTERVAL);
            let Ok(text) = std::fs::read_to_string(config::config_path()) else {
                continue;
            };
            if text == shared.applied_text() {
                continue;
            }
            match serde_json::from_str::<config::Config>(&text) {
                Ok(mut parsed) => {
                    parsed.normalize();
                    shared.apply_external_config(text, parsed);
                    tray::apply_visibility(&shared);
                    apply_log_settings(&shared);
                    shared.bump_mods_generation();
                    shared.set_config_notice("检测到外部修改，已重新加载配置".to_string());
                    shared.wake_ui();
                }
                Err(error) => {
                    log::line(&format!("config watch: parse failed: {error}"));
                }
            }
        });
}
