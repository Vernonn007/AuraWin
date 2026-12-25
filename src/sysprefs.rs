//! Windows-side preferences: start with Windows, and run on the faster graphics card.
use crate::config::Settings;
use windows::core::{w, PCWSTR};
use windows::Win32::System::Registry::*;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

unsafe fn set_string(subkey: PCWSTR, name: &str, value: &str) {
    let mut key = HKEY::default();
    if RegCreateKeyExW(HKEY_CURRENT_USER, subkey, None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).is_ok() {
        let data = wide(value);
        let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
        let name = wide(name);
        let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes));
        let _ = RegCloseKey(key);
    }
}

unsafe fn delete_value(subkey: PCWSTR, name: &str) {
    let mut key = HKEY::default();
    if RegOpenKeyExW(HKEY_CURRENT_USER, subkey, None, KEY_SET_VALUE, &mut key).is_ok() {
        let name = wide(name);
        let _ = RegDeleteValueW(key, PCWSTR(name.as_ptr()));
        let _ = RegCloseKey(key);
    }
}

pub fn apply(s: &Settings) {
    let exe = match std::env::current_exe() {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(_) => return,
    };
    unsafe {
        let run = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        if s.launch_at_login {
            set_string(run, "AuraWin", &format!("\"{exe}\""));
        } else {
            delete_value(run, "AuraWin");
        }
        let gpu = w!("Software\\Microsoft\\DirectX\\UserGpuPreferences");
        if s.prefer_high_performance_gpu {
            set_string(gpu, &exe, "GpuPreference=2;");
        } else {
            delete_value(gpu, &exe);
        }
    }
}
