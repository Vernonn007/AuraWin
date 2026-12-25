#![cfg_attr(not(test), windows_subsystem = "windows")]
//! AuraWin (Rust): a music-reactive ambient light along the screen edge. The tray app draws the light; the settings are a
//! separate window (`aurawin.exe --settings`) that writes a JSON file the tray app watches.
mod audio;
mod config;
mod gpu;
mod light;
mod media;
mod notch;
mod overlay;
mod render;
mod settings_ui;
mod sysprefs;
mod theme;
mod visual;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::*;

const WM_TRAY: u32 = WM_APP + 1;
const CMD_SETTINGS: usize = 1;
const CMD_TOGGLE: usize = 2;
const CMD_QUIT: usize = 3;

static CONTROL: std::sync::OnceLock<Arc<render::Control>> = std::sync::OnceLock::new();

/// The icon built into the exe (resource 1), at the tray's size.
unsafe fn tray_icon(hinst: windows::Win32::Foundation::HINSTANCE) -> HICON {
    let size = GetSystemMetrics(SM_CXSMICON);
    match LoadImageW(Some(hinst), PCWSTR(1 as *const u16), IMAGE_ICON, size, size, LR_DEFAULTCOLOR) {
        Ok(h) => HICON(h.0),
        Err(_) => LoadIconW(None, IDI_APPLICATION).unwrap_or_default(),
    }
}

fn open_settings() {
    // already open: bring it to the front instead of opening a second one
    unsafe {
        if let Ok(h) = FindWindowW(w!("Window Class"), w!("AuraWin")) {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = SetForegroundWindow(h);
            return;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe).arg("--settings").spawn();
    }
}

unsafe extern "system" fn tray_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            let event = (lparam.0 & 0xFFFF) as u32;
            if event == WM_LBUTTONUP {
                open_settings();
            } else if event == WM_RBUTTONUP {
                if let Some(control) = CONTROL.get() {
                    let enabled = control.settings.lock().unwrap().template.enabled;
                    if let Ok(menu) = CreatePopupMenu() {
                        let _ = AppendMenuW(menu, MF_STRING, CMD_SETTINGS, w!("Settings…"));
                        let _ = AppendMenuW(menu, MF_STRING, CMD_TOGGLE, if enabled { w!("Turn the light off") } else { w!("Turn the light on") });
                        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit AuraWin"));
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        let _ = SetForegroundWindow(hwnd);
                        let _ = TrackPopupMenu(menu, TPM_RIGHTBUTTON, pt.x, pt.y, Some(0), hwnd, None);
                        let _ = DestroyMenu(menu);
                    }
                }
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            match wparam.0 & 0xFFFF {
                CMD_SETTINGS => open_settings(),
                CMD_TOGGLE => {
                    if let Some(control) = CONTROL.get() {
                        let mut guard = control.settings.lock().unwrap();
                        let mut s = (**guard).clone();
                        let on = !s.template.enabled;
                        s.template.enabled = on;
                        for p in s.monitors.values_mut() {
                            p.enabled = on;
                        }
                        config::save(&s);
                        *guard = Arc::new(s);
                    }
                }
                CMD_QUIT => {
                    if let Some(control) = CONTROL.get() {
                        control.quit.store(true, Ordering::SeqCst);
                    }
                    PostQuitMessage(0);
                }
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn main() {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if std::env::args().any(|a| a == "--settings") {
        settings_ui::run();
        return;
    }
    unsafe {
        // one tray app at a time
        let _ = CreateMutexW(None, true, w!("AuraWinRsSingleInstance"));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            open_settings(); // started again: show the settings, as there is nothing else to see
            return;
        }

        let control = Arc::new(render::Control {
            quit: std::sync::atomic::AtomicBool::new(false),
            settings: Mutex::new(Arc::new(config::load())),
        });
        let _ = CONTROL.set(control.clone());
        let media = media::start();
        let render_control = control.clone();
        let render_thread = std::thread::Builder::new()
            .name("render".into())
            .spawn(move || render::run(render_control, media))
            .ok();

        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(tray_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("AuraWinRsTray"),
            ..Default::default()
        };
        RegisterClassExW(&class);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("AuraWinRsTray"),
            w!("AuraWin tray"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default();

        let mut tip = [0u16; 128];
        for (i, c) in "AuraWin".encode_utf16().enumerate() {
            tip[i] = c;
        }
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY,
            hIcon: tray_icon(hinst.into()),
            szTip: tip,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        control.quit.store(true, Ordering::SeqCst);
        let _ = Shell_NotifyIconW(NIM_DELETE, &mut nid);
        if let Some(t) = render_thread {
            let _ = t.join();
        }
    }
}
