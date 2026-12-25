//! One click-through, always-on-top layered window per display; the light is drawn into its bitmap and shown with
//! UpdateLayeredWindow (per-pixel alpha).
use std::ffi::c_void;
use windows::core::w;
use windows::core::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, PartialEq, Debug)]
pub struct Monitor {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

unsafe extern "system" fn monitor_proc(hmon: HMONITOR, _dc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
    let list = &mut *(data.0 as *mut Vec<Monitor>);
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
    if GetMonitorInfoW(hmon, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
        let r = info.monitorInfo.rcMonitor;
        let len = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
        list.push(Monitor {
            name: String::from_utf16_lossy(&info.szDevice[..len]),
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        });
    }
    BOOL(1)
}

pub fn monitors() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(None, None, Some(monitor_proc), LPARAM(&mut list as *mut Vec<Monitor> as isize));
    }
    #[cfg(feature = "shots")]
    if std::env::var("AURAWIN_TWO").is_ok() {
        list.push(Monitor { name: r"\\.\DISPLAY2".into(), x: 1920, y: 0, w: 1920, h: 1080 });
    }
    list
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn register_class() {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: hinst.into(),
            lpszClassName: w!("AuraWinRsOverlay"),
            ..Default::default()
        };
        RegisterClassExW(&class);
    }
}

pub struct Overlay {
    pub monitor: Monitor,
    pub hwnd: HWND,
    memdc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    pub bits: *mut u8,
    pub ctx: *mut c_void,
    pub visible: bool,
}

impl Overlay {
    pub fn new(monitor: Monitor) -> Result<Overlay, String> {
        register_class();
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            // layered | transparent (click-through) | tool window (no taskbar button) | no-activate | topmost
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST;
            let hwnd = CreateWindowExW(
                ex,
                w!("AuraWinRsOverlay"),
                w!("AuraWin edge"),
                WS_POPUP,
                monitor.x,
                monitor.y,
                monitor.w,
                monitor.h,
                None,
                None,
                Some(hinst.into()),
                None,
            )
            .map_err(|e| format!("cannot create the overlay window: {e}"))?;
            let screen = GetDC(None);
            let memdc = CreateCompatibleDC(Some(screen));
            let mut info = BITMAPINFO::default();
            info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
            info.bmiHeader.biWidth = monitor.w;
            info.bmiHeader.biHeight = -monitor.h; // top-down
            info.bmiHeader.biPlanes = 1;
            info.bmiHeader.biBitCount = 32;
            let mut bits: *mut c_void = std::ptr::null_mut();
            let bitmap = CreateDIBSection(Some(screen), &info, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|e| format!("cannot create the overlay bitmap: {e}"))?;
            ReleaseDC(None, screen);
            let old = SelectObject(memdc, bitmap.into());
            Ok(Overlay { monitor, hwnd, memdc, bitmap, old, bits: bits as *mut u8, ctx: std::ptr::null_mut(), visible: false })
        }
    }

    pub fn show(&mut self) {
        if !self.visible {
            unsafe {
                let _ = SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    self.monitor.x,
                    self.monitor.y,
                    self.monitor.w,
                    self.monitor.h,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
            }
            self.visible = true;
        }
    }

    pub fn hide(&mut self) {
        if self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
        }
    }

    pub fn present(&self, opacity: u8) {
        unsafe {
            let screen = GetDC(None);
            let dst = POINT { x: self.monitor.x, y: self.monitor.y };
            let size = SIZE { cx: self.monitor.w, cy: self.monitor.h };
            let src = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: opacity, AlphaFormat: 1 };
            let _ = UpdateLayeredWindow(
                self.hwnd,
                Some(screen),
                Some(&dst),
                Some(&size),
                Some(self.memdc),
                Some(&src),
                windows::Win32::Foundation::COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            ReleaseDC(None, screen);
        }
    }

    /// Put this window directly under `above` (the notch app), so its pill always covers the light.
    /// Leaves the light out of screenshots and screen recordings (or puts it back in).
    pub fn set_capture_visible(&self, visible: bool) {
        unsafe {
            let _ = SetWindowDisplayAffinity(self.hwnd, if visible { WDA_NONE } else { WDA_EXCLUDEFROMCAPTURE });
        }
    }

    pub fn place_under(&self, above: HWND) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(above), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }

    pub fn raise(&self) {
        unsafe {
            let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.memdc, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.memdc);
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
