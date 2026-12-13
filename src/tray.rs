//! Tray icon, context menu, OSD/Notice host window, and power broadcast listener.

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, PostMessageW, RegisterClassW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, MF_CHECKED, MF_SEPARATOR, MF_STRING, PBT_APMPOWERSTATUSCHANGE,
    PBT_APMRESUMEAUTOMATIC, PBT_APMRESUMESUSPEND, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_POWERBROADCAST,
    WM_RBUTTONUP, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};

use crate::state::{Shared, WM_APP_NOTICE, WM_APP_OSD};

const TRAY_CALLBACK: u32 = WM_APP + 1;
const COMMAND_SHOW: usize = 1;
const COMMAND_AUTOSTART: usize = 2;
const COMMAND_CONSOLE: usize = 3;
const COMMAND_EXIT: usize = 4;

static SHARED: OnceLock<Arc<Shared>> = OnceLock::new();
static ICON_VISIBLE: AtomicBool = AtomicBool::new(false);

pub fn spawn(shared: Arc<Shared>) {
    let _ = SHARED.set(shared);
    std::thread::Builder::new()
        .name("shell".to_string())
        .spawn(|| unsafe { run() })
        .expect("failed to spawn shell thread");
}

pub fn apply_visibility(shared: &Arc<Shared>) {
    let want = shared
        .config
        .read()
        .map(|c| c.show_tray_icon)
        .unwrap_or(true);
    let raw = shared.shell_window.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    let window = HWND(raw as *mut core::ffi::c_void);
    let visible = ICON_VISIBLE.load(Ordering::SeqCst);
    unsafe {
        if want && !visible {
            add_icon(window);
        } else if !want && visible {
            remove_icon(window);
        }
    }
}

pub fn wake_shell() {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let raw = shared.shell_window.load(Ordering::SeqCst);
    if raw == 0 {
        return;
    }
    unsafe {
        let window = HWND(raw as *mut core::ffi::c_void);
        let _ = PostMessageW(Some(window), WM_APP_NOTICE, WPARAM(0), LPARAM(0));
    }
}

unsafe fn run() {
    let class_name = crate::win::wide("EcoQoSWinMod.Shell");
    let class = WNDCLASSW {
        lpfnWndProc: Some(window_proc),
        hInstance: crate::win::module_instance(),
        lpszClassName: crate::win::pcw(&class_name),
        ..Default::default()
    };
    if RegisterClassW(&class) == 0 {
        crate::log::line("tray: RegisterClassW failed");
        return;
    }

    let window = match CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        crate::win::pcw(&class_name),
        crate::win::pcw(&class_name),
        WS_OVERLAPPED,
        0,
        0,
        0,
        0,
        None,
        None,
        Some(crate::win::module_instance()),
        None,
    ) {
        Ok(window) => window,
        Err(error) => {
            crate::log::line(&format!("tray: CreateWindowExW failed: {error}"));
            return;
        }
    };

    if let Some(shared) = SHARED.get() {
        shared.set_shell_window(window);
        if shared.config.read().map(|c| c.show_tray_icon).unwrap_or(true) {
            add_icon(window);
        }
    }

    let mut message = Default::default();
    while GetMessageW(&mut message, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&message);
        let _ = DispatchMessageW(&message);
    }

    remove_icon(window);
    crate::osd::dispose();
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        TRAY_CALLBACK => {
            match lparam.0 as u32 {
                WM_LBUTTONUP => request_show(),
                WM_RBUTTONUP => show_menu(window),
                _ => {}
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            on_command(wparam.0 & 0xFFFF);
            LRESULT(0)
        }
        WM_APP_OSD => {
            show_pending_osd();
            LRESULT(0)
        }
        WM_APP_NOTICE => {
            crate::notice::serve();
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            on_power_broadcast(wparam.0 as u32);
            LRESULT(0)
        }
        WM_DESTROY => {
            crate::osd::dispose();
            crate::notice::dispose();
            LRESULT(0)
        }
        _ => DefWindowProcW(window, message, wparam, lparam),
    }
}

fn request_show() {
    if let Some(shared) = SHARED.get() {
        shared.show_requested.store(true, Ordering::SeqCst);
        shared.wake_ui();
    }
}

fn on_power_broadcast(code: u32) {
    match code {
        PBT_APMPOWERSTATUSCHANGE => {
            crate::profiles::request(crate::profiles::WakeReason::PowerChange);
        }
        PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => {
            crate::display::invalidate();
            crate::profiles::request(crate::profiles::WakeReason::Resume);
        }
        _ => {}
    }
}

fn on_command(command: usize) {
    let Some(shared) = SHARED.get() else {
        return;
    };
    match command {
        COMMAND_SHOW => {
            shared.show_requested.store(true, Ordering::SeqCst);
            shared.wake_ui();
        }
        COMMAND_AUTOSTART => {
            shared.autostart_toggle_requested.store(true, Ordering::SeqCst);
            shared.wake_ui();
        }
        COMMAND_CONSOLE => {
            shared.console_toggle_requested.store(true, Ordering::SeqCst);
            shared.wake_ui();
        }
        COMMAND_EXIT => {
            shared.exit_requested.store(true, Ordering::SeqCst);
            shared.wake_ui();
        }
        _ => {}
    }
}

fn show_pending_osd() {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let text = shared
        .osd_queue
        .lock()
        .ok()
        .and_then(|mut q| q.pop_front());
    let Some(text) = text else {
        return;
    };
    let duration = shared
        .config
        .read()
        .map(|c| c.osd.duration_ms)
        .unwrap_or(crate::config::OSD_HOLD_DEFAULT_MS);
    crate::osd::show(&text, duration);
}

unsafe fn show_menu(window: HWND) {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let Ok(menu) = CreatePopupMenu() else {
        return;
    };
    let autostart = crate::autostart::is_enabled();
    let console = shared.config.read().map(|c| c.log.console).unwrap_or(false);

    let show_label = crate::win::wide("打开设置");
    let autostart_label = crate::win::wide(if autostart { "取消开机自启" } else { "开机自启" });
    let console_label = crate::win::wide("命令提示符");
    let exit_label = crate::win::wide("退出");

    let _ = AppendMenuW(menu, MF_STRING, COMMAND_SHOW, PCWSTR(show_label.as_ptr()));
    let console_flags = if console { MF_STRING | MF_CHECKED } else { MF_STRING };
    let _ = AppendMenuW(menu, console_flags, COMMAND_CONSOLE, PCWSTR(console_label.as_ptr()));
    let _ = AppendMenuW(menu, MF_STRING, COMMAND_AUTOSTART, PCWSTR(autostart_label.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
    let _ = AppendMenuW(menu, MF_STRING, COMMAND_EXIT, PCWSTR(exit_label.as_ptr()));

    let mut cursor = POINT::default();
    let _ = GetCursorPos(&mut cursor);
    let _ = SetForegroundWindow(window);
    let selected = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN,
        cursor.x,
        cursor.y,
        None,
        window,
        None,
    );
    let _ = DestroyMenu(menu);
    let _ = PostMessageW(Some(window), WM_NULL, WPARAM(0), LPARAM(0));
    if selected.as_bool() {
        on_command(selected.0 as usize);
    }
}

unsafe fn add_icon(window: HWND) {
    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    data.uCallbackMessage = TRAY_CALLBACK;

    let icon = crate::icon::hicon();
    data.uFlags = if icon.is_invalid() {
        NIF_MESSAGE | NIF_TIP
    } else {
        NIF_MESSAGE | NIF_ICON | NIF_TIP
    };
    data.hIcon = icon;

    let tip = crate::win::wide("EcoQoS WinMod");
    for (i, u) in tip.iter().take(data.szTip.len() - 1).enumerate() {
        data.szTip[i] = *u;
    }

    if Shell_NotifyIconW(NIM_ADD, &data).as_bool() {
        ICON_VISIBLE.store(true, Ordering::SeqCst);
    }
}

unsafe fn remove_icon(window: HWND) {
    if !ICON_VISIBLE.swap(false, Ordering::SeqCst) {
        return;
    }
    let mut data: NOTIFYICONDATAW = std::mem::zeroed();
    data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = window;
    data.uID = 1;
    let _ = Shell_NotifyIconW(NIM_DELETE, &data);
}
