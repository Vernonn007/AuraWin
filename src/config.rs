//! Settings: the same file and format as the Windows (WPF) version of AuraWin, `%APPDATA%\AuraWin\settings.json`, so
//! everything set there is picked up here (and the other way round). The tray app and the settings window are
//! separate processes; the tray app notices when the file changes.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::SystemTime;

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum ColorMode {
    AlbumArtGradient,
    AlbumArtSolid,
    Rainbow,
    SingleColor,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum DisplayMode {
    Always,
    OnlyWhilePlaying,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum HaloMode {
    OneStretch,
    Ring,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum NotchMode {
    Off,
    Auto,
    Manual,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Debug)]
pub enum PerformanceMode {
    Smooth,
    Balanced,
    Saver,
}

/// Every look-and-feel setting for one display.
#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default, rename_all = "PascalCase")]
pub struct Profile {
    pub enabled: bool,
    pub color_mode: ColorMode,
    pub single_color_hex: String,
    pub saturation: f64,
    pub glow: f64,
    pub reactivity: f64,
    pub bass_sensitivity: f64,
    pub vocal_sensitivity: f64,
    pub halo_thickness: f64,
    pub halo_idle: f64,
    pub halo_beat_punch: f64,
    pub halo_speed: f64,
    pub halo_roundness: f64,
    pub halo_haze: f64,
    pub halo_bumps: f64,
    pub halo_mode: HaloMode,
    pub halo_length: f64,
    pub halo_pull_back: f64,
    pub halo_shimmer: bool,
    pub bass_flash_on: bool,
    pub bass_flash_hex: String,
    pub bass_flash_strength: f64,
    pub corner_radius: f64,
    pub edge_inset: f64,
    pub notch_mode: NotchMode,
    pub notch_width: f64,
    pub notch_height: f64,
    pub notch_radius: f64,
    pub notch_gap: f64,
    pub notch_top: f64,
    pub notch_app_name: String,
    pub notch_behind: bool,
}

impl Default for Profile {
    fn default() -> Self {
        Profile {
            enabled: true,
            color_mode: ColorMode::AlbumArtGradient,
            single_color_hex: "#00E5FF".into(),
            saturation: 1.7,
            glow: 0.6,
            reactivity: 0.85,
            bass_sensitivity: 0.8,
            vocal_sensitivity: 0.6,
            halo_thickness: 3.0,
            halo_idle: 0.10,
            halo_beat_punch: 0.8,
            halo_speed: 0.5,
            halo_roundness: 0.35,
            halo_haze: 0.5,
            halo_bumps: 0.6,
            halo_mode: HaloMode::Ring,
            halo_length: 0.6,
            halo_pull_back: 0.5,
            halo_shimmer: false,
            bass_flash_on: false,
            bass_flash_hex: "#FFFFFF".into(),
            bass_flash_strength: 0.8,
            corner_radius: 0.0,
            edge_inset: 0.0,
            notch_mode: NotchMode::Off,
            notch_width: 220.0,
            notch_height: 34.0,
            notch_radius: 18.0,
            notch_gap: 0.0,
            notch_top: 0.0,
            notch_app_name: String::new(),
            notch_behind: false,
        }
    }
}

impl Profile {
    /// Copies every look setting (but not Enabled and not the shape) from another profile, like the Windows app's "copy to all".
    pub fn copy_look_from(&mut self, o: &Profile) {
        let enabled = self.enabled;
        let keep_shape = (
            self.corner_radius, self.edge_inset, self.notch_mode, self.notch_width, self.notch_height,
            self.notch_radius, self.notch_gap, self.notch_top, self.notch_app_name.clone(),
        );
        *self = o.clone();
        self.enabled = enabled;
        self.corner_radius = keep_shape.0;
        self.edge_inset = keep_shape.1;
        self.notch_mode = keep_shape.2;
        self.notch_width = keep_shape.3;
        self.notch_height = keep_shape.4;
        self.notch_radius = keep_shape.5;
        self.notch_gap = keep_shape.6;
        self.notch_top = keep_shape.7;
        self.notch_app_name = keep_shape.8;
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Debug)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub color_sample_count: i32,
    pub display_mode: DisplayMode,
    pub frame_rate: i32,
    pub show_debug_overlay: bool,
    pub launch_at_login: bool,
    pub performance: PerformanceMode,
    pub show_in_capture: bool,
    pub hardware_overlay: bool,
    pub prefer_high_performance_gpu: bool,
    pub extra_music_apps: String,
    pub extra_music_sites: String,
    pub template: Profile,
    pub monitors: BTreeMap<String, Profile>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            color_sample_count: 4,
            display_mode: DisplayMode::OnlyWhilePlaying,
            frame_rate: 60,
            show_debug_overlay: false,
            launch_at_login: false,
            performance: PerformanceMode::Balanced,
            show_in_capture: false,
            hardware_overlay: false,
            prefer_high_performance_gpu: true,
            extra_music_apps: String::new(),
            extra_music_sites: String::new(),
            template: Profile::default(),
            monitors: BTreeMap::new(),
        }
    }
}

impl Settings {
    /// The profile of a display; a display that has none yet starts from the template.
    pub fn profile(&self, device: &str) -> Profile {
        self.monitors.get(device).cloned().unwrap_or_else(|| self.template.clone())
    }

    /// Mutable profile for the settings window; creates it from the template the first time (like the Windows app).
    pub fn profile_mut(&mut self, device: &str) -> &mut Profile {
        let template = self.template.clone();
        self.monitors.entry(device.to_string()).or_insert(template)
    }

    pub fn effective_fps(&self) -> f64 {
        let fps = self.frame_rate.clamp(10, 240) as f64;
        if self.performance == PerformanceMode::Saver { fps.min(30.0) } else { fps }
    }
}

pub fn path() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    base.join("AuraWin").join("settings.json")
}

pub fn load() -> Settings {
    let text = match std::fs::read_to_string(path()) {
        Ok(t) => t,
        Err(_) => return Settings::default(),
    };
    // The file may start with a byte-order mark.
    let text = text.trim_start_matches('\u{feff}');
    serde_json::from_str(text).unwrap_or_default()
}

pub fn save(settings: &Settings) {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(text) = serde_json::to_string_pretty(settings) {
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, &p).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }
}

pub fn modified() -> Option<SystemTime> {
    std::fs::metadata(path()).and_then(|m| m.modified()).ok()
}

/// "#RRGGBB" to 0..255 channels; falls back to cyan.
pub fn parse_hex(text: &str) -> [u8; 3] {
    let h = text.trim().trim_start_matches('#');
    // WPF can also write "#AARRGGBB".
    let h = if h.len() == 8 { &h[2..] } else { h };
    if h.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&h[0..2], 16),
            u8::from_str_radix(&h[2..4], 16),
            u8::from_str_radix(&h[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    [0, 229, 255]
}

pub fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

/// "\\.\DISPLAY2" -> 2
pub fn display_number(device: &str, index: usize) -> usize {
    let digits: String = device.chars().rev().take_while(|c| c.is_ascii_digit()).collect::<Vec<_>>().into_iter().rev().collect();
    digits.parse().unwrap_or(index + 1)
}
