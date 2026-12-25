#![windows_subsystem = "windows"]
//! AuraWin setup: installs, updates (overwrites the old version, keeps your settings) and uninstalls AuraWin.
//! The app itself is built into this file. Run it again any time to update; the same file is copied next to the app as
//! `uninstall.exe` and is what Windows "Apps & features" runs to uninstall.
#[allow(dead_code)]
#[path = "../../src/config.rs"]
mod config;

mod music;
#[allow(dead_code)]
#[path = "../../src/gpu.rs"]
mod gpu;
#[allow(dead_code)]
#[path = "../../src/light.rs"]
mod light;
#[allow(dead_code)]
#[path = "../../src/theme.rs"]
mod theme;
#[allow(dead_code)]
#[path = "../../src/visual.rs"]
mod visual;

use config::{HaloMode, Profile};
use eframe::egui::{self, pos2, vec2, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Ui};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use theme::Kind;
use windows::core::{w, Interface, PCWSTR};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

static APP_EXE: &[u8] = include_bytes!(env!("AURAWIN_EXE"));
const VERSION: &str = env!("CARGO_PKG_VERSION");
const UNINSTALL_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\AuraWinRust");

const NO_WINDOW: u32 = 0x0800_0000;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn default_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\")).join("Programs").join("AuraWin")
}

fn start_menu_link() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Microsoft")
        .join("Windows")
        .join("Start Menu")
        .join("Programs")
        .join("AuraWin.lnk")
}

// ---------------------------------------------------------------- registry helpers

unsafe fn reg_set(key: HKEY, name: &str, value: &str) {
    let data = wide(value);
    let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2);
    let name = wide(name);
    let _ = RegSetValueExW(key, PCWSTR(name.as_ptr()), None, REG_SZ, Some(bytes));
}

unsafe fn reg_get(key: HKEY, name: &str) -> Option<String> {
    let name = wide(name);
    let mut size = 0u32;
    if RegGetValueW(key, PCWSTR::null(), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, None, Some(&mut size)).is_err() || size == 0 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize / 2) + 1];
    if RegGetValueW(key, PCWSTR::null(), PCWSTR(name.as_ptr()), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut _), Some(&mut size)).is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

struct Installed {
    dir: PathBuf,
    version: String,
}

fn installed() -> Option<Installed> {
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, UNINSTALL_KEY, None, KEY_READ, &mut key).is_err() {
            return None;
        }
        let dir = reg_get(key, "InstallLocation");
        let version = reg_get(key, "DisplayVersion").unwrap_or_default();
        let _ = RegCloseKey(key);
        let dir = PathBuf::from(dir?);
        if dir.join("aurawin.exe").exists() {
            Some(Installed { dir, version })
        } else {
            None
        }
    }
}

// ---------------------------------------------------------------- actions

fn stop_running() {
    // Also closes the older .NET AuraWin (same file name), so nothing keeps the files locked.
    let _ = std::process::Command::new("taskkill").args(["/F", "/IM", "AuraWin.exe"]).creation_flags(NO_WINDOW).output();
    std::thread::sleep(std::time::Duration::from_millis(700));
}

fn make_shortcut(link: &Path, target: &Path, dir: &Path) -> windows::core::Result<()> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let shell: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let t = wide(&target.to_string_lossy());
        let d = wide(&dir.to_string_lossy());
        shell.SetPath(PCWSTR(t.as_ptr()))?;
        shell.SetWorkingDirectory(PCWSTR(d.as_ptr()))?;
        shell.SetDescription(w!("AuraWin - ambient edge light"))?;
        let file: IPersistFile = shell.cast()?;
        if let Some(parent) = link.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let l = wide(&link.to_string_lossy());
        file.Save(PCWSTR(l.as_ptr()), true)
    }
}

fn write_retry(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let mut last = None;
    for _ in 0..10 {
        match std::fs::write(path, data) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(400));
            }
        }
    }
    Err(last.unwrap())
}

#[derive(Clone)]
struct Options {
    dir: String,
    shortcut: bool,
    autostart: bool,
    launch: bool,
    /// uninstall the old (.NET, Inno Setup) AuraWin first
    replace_legacy: bool,
}

/// The older AuraWin (2.x, made with Inno Setup).
#[derive(Clone)]
struct Legacy {
    exe: PathBuf,
    version: String,
}

const LEGACY_ID: &str = "{B7C1E5A2-4F3D-4C8B-9A61-0A0B1C2D3E4F}_is1";

fn parse_exe(cmd: &str) -> PathBuf {
    let cmd = cmd.trim();
    if let Some(rest) = cmd.strip_prefix('"') {
        PathBuf::from(rest.split('"').next().unwrap_or(""))
    } else {
        let lower = cmd.to_lowercase();
        PathBuf::from(&cmd[..lower.find(".exe").map(|i| i + 4).unwrap_or(cmd.len())])
    }
}

fn find_legacy() -> Option<Legacy> {
    let base = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";
    let wow = "Software\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\";
    let tries = [(HKEY_CURRENT_USER, format!("{base}{LEGACY_ID}")), (HKEY_LOCAL_MACHINE, format!("{base}{LEGACY_ID}")), (HKEY_LOCAL_MACHINE, format!("{wow}{LEGACY_ID}"))];
    unsafe {
        for (hive, sub) in tries {
            let sub = wide(&sub);
            let mut key = HKEY::default();
            if RegOpenKeyExW(hive, PCWSTR(sub.as_ptr()), None, KEY_READ, &mut key).is_err() {
                continue;
            }
            let cmd = reg_get(key, "UninstallString");
            let version = reg_get(key, "DisplayVersion").unwrap_or_default();
            let _ = RegCloseKey(key);
            if let Some(cmd) = cmd {
                let exe = parse_exe(&cmd);
                if exe.exists() {
                    return Some(Legacy { exe, version });
                }
            }
        }
    }
    // no registry entry (or a broken one): look for the Inno uninstaller next to the program
    let mut dirs = vec![default_dir()];
    for var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(p) = std::env::var_os(var) {
            dirs.push(PathBuf::from(p).join("AuraWin"));
        }
    }
    for d in dirs {
        let exe = d.join("unins000.exe");
        if exe.exists() {
            return Some(Legacy { exe, version: String::new() });
        }
    }
    None
}

/// Installing over the old version: its own uninstaller and its entry in Windows Settings would only remove the new one.
fn forget_legacy(dir: &Path) {
    let Some(l) = find_legacy() else { return };
    if l.exe.parent() != Some(dir) {
        return;
    }
    for f in ["unins000.exe", "unins000.dat", "unins000.msg"] {
        let _ = std::fs::remove_file(dir.join(f));
    }
    let key = wide(&format!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\{LEGACY_ID}"));
    unsafe {
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()));
    }
}

/// Can the old version be overwritten where it is (it can't in Program Files without an administrator)?
fn writable(dir: &Path) -> bool {
    let probe = dir.join("aurawin-setup.tmp");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(probe);
    ok
}

fn remove_legacy(l: &Legacy, say: &dyn Fn(&str)) {
    // `start /wait` lets Windows ask for administrator rights if the old copy was installed for all users
    let cmd = format!("/C start /wait \"\" \"{}\" /VERYSILENT /SUPPRESSMSGBOXES /NORESTART", l.exe.display());
    let _ = std::process::Command::new("cmd").raw_arg(cmd).creation_flags(NO_WINDOW).status();
    // the Inno uninstaller hands over to a temporary copy of itself, so wait until it is really gone
    for _ in 0..90 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if find_legacy().is_none() {
            break;
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(1200));
    if find_legacy().is_some() {
        say("The old version did not finish uninstalling, so the new one goes over it instead.");
    }
}

fn do_install(opt: &Options, log: &Arc<Mutex<Vec<String>>>) -> Result<(), String> {
    let say = |t: &str| log.lock().unwrap().push(t.to_string());
    let dir = PathBuf::from(opt.dir.trim());
    say("Closing AuraWin if it is running…");
    stop_running();
    if opt.replace_legacy {
        if let Some(l) = find_legacy() {
            say("Uninstalling the old version…");
            remove_legacy(&l, &say);
        }
    }
    if !opt.replace_legacy {
        forget_legacy(&dir);
    }
    say("Copying files…");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let exe = dir.join("aurawin.exe");
    write_retry(&exe, APP_EXE).map_err(|e| format!("Cannot write {}: {e}", exe.display()))?;
    // the uninstaller / updater: this same file
    if let Ok(me) = std::env::current_exe() {
        let _ = std::fs::copy(&me, dir.join("uninstall.exe"));
    }
    if opt.shortcut {
        say("Adding a Start menu shortcut…");
        let _ = make_shortcut(&start_menu_link(), &exe, &dir);
    } else {
        let _ = std::fs::remove_file(start_menu_link());
    }
    say("Registering with Windows (Apps & features)…");
    unsafe {
        let mut key = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, UNINSTALL_KEY, None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).is_ok() {
            reg_set(key, "DisplayName", "AuraWin");
            reg_set(key, "DisplayVersion", VERSION);
            reg_set(key, "Publisher", "Vernon");
            reg_set(key, "InstallLocation", &dir.to_string_lossy());
            reg_set(key, "DisplayIcon", &exe.to_string_lossy());
            reg_set(key, "UninstallString", &format!("\"{}\" --uninstall", dir.join("uninstall.exe").display()));
            let one = 1u32.to_le_bytes();
            for name in ["NoModify", "NoRepair"] {
                let n = wide(name);
                let _ = RegSetValueExW(key, PCWSTR(n.as_ptr()), None, REG_DWORD, Some(&one));
            }
            let _ = RegCloseKey(key);
        }
    }
    // start with Windows is a setting of the app itself (the app writes the Run entry from it), so set it there; settings are kept
    let mut settings = config::load();
    if settings.launch_at_login != opt.autostart {
        settings.launch_at_login = opt.autostart;
        config::save(&settings);
    }
    if opt.autostart {
        unsafe {
            let mut key = HKEY::default();
            if RegCreateKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_SET_VALUE, None, &mut key, None).is_ok() {
                reg_set(key, "AuraWin", &format!("\"{}\"", exe.display()));
                let _ = RegCloseKey(key);
            }
        }
    }
    if opt.launch {
        say("Starting AuraWin…");
        let _ = std::process::Command::new(&exe).current_dir(&dir).spawn();
    }
    say("Done.");
    Ok(())
}

/// The folder to clear once this program (which may be running from it) has closed.
static LEFT_OVER: Mutex<Option<PathBuf>> = Mutex::new(None);

/// Removes `uninstall.exe`, and the folder if nothing else is in it. A small hidden helper waits for this program to close.
fn clear_left_over() {
    let Some(dir) = LEFT_OVER.lock().unwrap().take() else { return };
    let d = dir.display();
    let wait = "ping 127.0.0.1 -n 3 >nul";
    let cmd = format!("/C {wait} & del /q \"{d}\\uninstall.exe\" & {wait} & del /q \"{d}\\uninstall.exe\" & rmdir \"{d}\"");
    let _ = std::process::Command::new("cmd").raw_arg(cmd).current_dir(std::env::temp_dir()).creation_flags(NO_WINDOW).spawn();
}

fn do_uninstall(dir: &Path, remove_settings: bool, log: &Arc<Mutex<Vec<String>>>) -> Result<(), String> {
    let say = |t: &str| log.lock().unwrap().push(t.to_string());
    say("Closing AuraWin…");
    stop_running();
    say("Removing shortcuts and registry entries…");
    let _ = std::fs::remove_file(start_menu_link());
    unsafe {
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, UNINSTALL_KEY);
        let mut key = HKEY::default();
        if RegOpenKeyExW(HKEY_CURRENT_USER, w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run"), None, KEY_SET_VALUE, &mut key).is_ok() {
            let _ = RegDeleteValueW(key, w!("AuraWin"));
            let _ = RegCloseKey(key);
        }
    }
    if remove_settings {
        say("Removing your settings…");
        if let Some(settings_dir) = config::path().parent() {
            let _ = std::fs::remove_file(settings_dir.join("settings.json"));
            let _ = std::fs::remove_file(settings_dir.join("ui-state.json"));
            let _ = std::fs::remove_file(settings_dir.join("aurawin-rs.log"));
        }
    }
    say("Removing program files…");
    let _ = std::fs::remove_file(dir.join("aurawin.exe"));
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let _ = std::fs::remove_dir_all(PathBuf::from(local).join("AuraWin").join("bin")); // the unpacked renderer
    }
    *LEFT_OVER.lock().unwrap() = Some(dir.to_path_buf());
    say("Done.");
    Ok(())
}

// ---------------------------------------------------------------- window

const SIZE: [f32; 2] = [900.0, 560.0];

type Rgb = (f32, f32, f32);

/// The light's own four colours, going round.
fn hue(at: f32) -> Rgb {
    let c = visual::FALLBACK_PALETTE;
    let x = at.rem_euclid(1.0) * 4.0;
    let (a, b, f) = (c[x as usize % 4], c[(x as usize + 1) % 4], x.fract());
    let f = f * f * (3.0 - 2.0 * f);
    let m = |i: usize| a[i] as f32 + (b[i] as f32 - a[i] as f32) * f;
    (m(0), m(1), m(2))
}

fn rgba(c: Rgb, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.0 as u8, c.1 as u8, c.2 as u8, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Only used when Direct3D isn't there: a plain soft edge.
fn plain_edge(p: &egui::Painter, r: Rect, t: f32) {
    let per = 2.0 * (r.width() + r.height());
    let (w, h) = (r.width() / per, r.height() / per);
    for (from, to, inward, s0, s1) in [
        (r.left_top(), r.right_top(), vec2(0.0, 1.0), 0.0, w),
        (r.right_top(), r.right_bottom(), vec2(-1.0, 0.0), w, w + h),
        (r.right_bottom(), r.left_bottom(), vec2(0.0, -1.0), w + h, 2.0 * w + h),
        (r.left_bottom(), r.left_top(), vec2(1.0, 0.0), 2.0 * w + h, 1.0),
    ] {
        let mut m = egui::Mesh::default();
        for i in 0..=40u32 {
            let f = i as f32 / 40.0;
            let at = from + (to - from) * f;
            let c = hue(s0 + (s1 - s0) * f - t * 0.04);
            m.colored_vertex(at, rgba(c, 0.7));
            m.colored_vertex(at + inward * 34.0, rgba(c, 0.0));
            if i > 0 {
                let k = i * 2;
                m.add_triangle(k - 2, k - 1, k);
                m.add_triangle(k - 1, k + 1, k);
            }
        }
        p.add(egui::Shape::mesh(m));
    }
}

#[derive(PartialEq, Clone, Copy)]
enum Stage {
    Welcome,
    Working,
    Finished,
}

struct App {
    uninstall_mode: bool,
    did_uninstall: bool,
    existing: Option<Installed>,
    legacy: Option<Legacy>,
    can_overwrite: bool,
    opt: Options,
    remove_settings: bool,
    edit_folder: bool,
    stage: Stage,
    expected: f32,
    progress: f32,
    music_on: bool,
    light: light::Light,
    picture: Option<egui::TextureHandle>,
    bloom: Option<egui::TextureHandle>,
    logo: egui::TextureHandle,
    temp: PathBuf,
    log: Arc<Mutex<Vec<String>>>,
    result: Arc<Mutex<Option<Result<(), String>>>>,
}

/// The light, very small and blurred: stretched over the window it becomes the glow on the room behind.
fn blurred(f: &light::Frame) -> egui::ColorImage {
    const W: usize = 72;
    const H: usize = 45;
    let mut px = vec![[0.0f32; 3]; W * H];
    for y in 0..f.h {
        for x in (0..f.w).step_by(2) {
            let i = (y * f.w + x) * 4;
            let o = &mut px[(y * H / f.h) * W + x * W / f.w];
            for c in 0..3 {
                o[c] += f.rgba[i + c] as f32;
            }
        }
    }
    let n = (f.w / 2 * f.h) as f32 / (W * H) as f32;
    for _ in 0..3 {
        for horizontal in [true, false] {
            let src = px.clone();
            for y in 0..H as i32 {
                for x in 0..W as i32 {
                    let mut sum = [0.0f32; 3];
                    for d in -5i32..=5 {
                        let (sx, sy) = if horizontal { (x + d, y) } else { (x, y + d) };
                        let s = src[sy.clamp(0, H as i32 - 1) as usize * W + sx.clamp(0, W as i32 - 1) as usize];
                        for c in 0..3 {
                            sum[c] += s[c];
                        }
                    }
                    px[y as usize * W + x as usize] = sum.map(|v| v / 11.0);
                }
            }
        }
    }
    let pixels = px.iter().map(|p| Color32::from_rgba_premultiplied((p[0] / n * 0.62).min(255.0) as u8, (p[1] / n * 0.62).min(255.0) as u8, (p[2] / n * 0.62).min(255.0) as u8, 0)).collect();
    egui::ColorImage { size: [W, H], pixels }
}

/// Centred text; with `t` every letter takes the light's colours, moving through the line.
fn headline(ui: &Ui, centre: Pos2, s: &str, font: FontId, lit: Option<f32>, alpha: f32) {
    let mut job = egui::text::LayoutJob::default();
    let n = s.chars().count().max(1) as f32;
    for (i, c) in s.chars().enumerate() {
        let col = match lit {
            Some(t) => {
                let (r, g, b) = hue(i as f32 / n * 0.7 - t * 0.06);
                let up = |v: f32| v + (255.0 - v) * 0.22;
                rgba((up(r), up(g), up(b)), alpha)
            }
            None => rgba((255.0, 255.0, 255.0), alpha),
        };
        job.append(&c.to_string(), 0.0, egui::TextFormat::simple(font.clone(), col));
    }
    let g = ui.fonts(|f| f.layout_job(job));
    ui.painter().galley(centre - g.size() / 2.0, g, Color32::WHITE);
}

fn check_width(ui: &Ui, label: &str) -> f32 {
    30.0 + ui.fonts(|f| f.layout_no_wrap(label.into(), theme::body(14.0), theme::TEXT)).size().x
}

fn check(ui: &mut Ui, left: Pos2, on: &mut bool, label: &str, accent: Color32) {
    let w = check_width(ui, label);
    let r = ui.interact(Rect::from_min_max(left - vec2(4.0, 14.0), left + vec2(w + 4.0, 14.0)), ui.id().with(label), Sense::click());
    if r.clicked() {
        *on = !*on;
    }
    let t = ui.ctx().animate_bool_with_time(r.id, *on, 0.12);
    let b = Rect::from_min_size(left + vec2(0.0, -10.0), vec2(20.0, 20.0));
    let off = Color32::from_rgba_unmultiplied(255, 255, 255, if r.hovered() { 44 } else { 26 });
    ui.painter().rect(b, egui::Rounding::same(6.0), off.gamma_multiply(1.0 - t), Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 60).gamma_multiply(1.0 - t)));
    ui.painter().rect_filled(b, egui::Rounding::same(6.0), accent.gamma_multiply(t));
    let c = b.center();
    ui.painter().add(egui::Shape::line(vec![c + vec2(-4.5, 0.2), c + vec2(-1.3, 3.6), c + vec2(4.8, -3.6)], Stroke::new(2.2_f32, theme::INK.gamma_multiply(t))));
    theme::text(ui, left + vec2(30.0, 0.0), Align2::LEFT_CENTER, label, theme::body(14.0), theme::TEXT);
    r.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, label));
    if r.has_focus() {
        ui.painter().rect_stroke(b.expand(3.0), egui::Rounding::same(8.0), Stroke::new(1.5_f32, accent));
    }
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
}

/// Small clickable words. Returns true when clicked.
fn link(ui: &mut Ui, pos: Pos2, align: Align2, label: &str) -> bool {
    let size = ui.fonts(|f| f.layout_no_wrap(label.into(), theme::semi(13.0), theme::TEXT)).size();
    let rect = align.anchor_size(pos, size);
    let r = ui.interact(rect.expand(5.0), ui.id().with(label), Sense::click());
    theme::text(ui, pos, align, label, theme::semi(13.0), if r.hovered() || r.has_focus() { Color32::WHITE } else { theme::SOFT });
    ui.painter().hline(rect.x_range(), rect.bottom() + 1.0, Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, if r.hovered() { 160 } else { 60 })));
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.clicked()
}

fn round_button(ui: &mut Ui, c: Pos2, id: &str, tip: &str) -> (bool, Color32) {
    let r = ui.interact(Rect::from_center_size(c, vec2(36.0, 36.0)), ui.id().with(id), Sense::click()).on_hover_text(tip);
    ui.painter().circle_filled(c, 17.0, Color32::from_rgba_unmultiplied(255, 255, 255, if r.hovered() { 46 } else { 22 }));
    if r.has_focus() {
        ui.painter().circle_stroke(c, 19.0, Stroke::new(1.5_f32, Color32::WHITE));
    }
    (r.clicked(), Color32::from_rgb(226, 230, 240))
}

fn look() -> Profile {
    Profile { halo_mode: HaloMode::Ring, halo_thickness: 3.0, halo_haze: 0.6, glow: 0.62, halo_bumps: 0.75, halo_roundness: 0.8, halo_idle: 0.25, reactivity: 1.0, halo_speed: 0.45, ..Profile::default() }
}

fn tile(ppp: f32, working: Option<f32>) -> light::Tile {
    let mut profile = look();
    if let Some(p) = working {
        // the light itself is the progress bar: it grows until it reaches all the way round
        profile.halo_mode = HaloMode::OneStretch;
        profile.halo_idle = 0.5;
    }
    let (w, h) = ((SIZE[0] * ppp) as u32, (SIZE[1] * ppp) as u32);
    light::Tile { id: "setup".into(), w, h, real_w: w as f32, profile, length: working.map(|p| 0.12 + 1.5 * p) }
}

impl App {
    fn new(ctx: &egui::Context) -> App {
        let uninstall_mode = std::env::args().any(|a| a == "--uninstall");
        let existing = installed();
        let legacy = if uninstall_mode { None } else { find_legacy() };
        let can_overwrite = legacy.as_ref().and_then(|l| l.exe.parent()).map(writable).unwrap_or(false);
        let dir = existing.as_ref().map(|e| e.dir.clone()).unwrap_or_else(default_dir);
        music::start();
        let source = |_t: f64| match music::now() {
            Some(spectrum) => {
                let bass = spectrum[..14].iter().sum::<f32>() / 14.0;
                visual::Snapshot { spectrum, bass_peak: bass * 0.7, level: 0.3 + 0.3 * bass }
            }
            None => visual::Snapshot { spectrum: [0.25; 64], bass_peak: 0.1, level: 0.3 },
        };
        let temp = std::env::temp_dir().join("AuraWinSetup");
        let repaint = ctx.clone();
        let light = light::Light::start(Some(temp.clone()), 60.0, source, move || repaint.request_repaint());
        App {
            uninstall_mode,
            did_uninstall: false,
            opt: Options { dir: dir.to_string_lossy().into_owned(), shortcut: true, autostart: config::load().launch_at_login, launch: true, replace_legacy: legacy.is_some() },
            existing,
            legacy,
            can_overwrite,
            remove_settings: false,
            edit_folder: false,
            stage: Stage::Welcome,
            expected: 5.0,
            progress: 0.0,
            music_on: true,
            light,
            picture: None,
            bloom: None,
            logo: theme::logo(ctx),
            temp,
            log: Arc::new(Mutex::new(Vec::new())),
            result: Arc::new(Mutex::new(None)),
        }
    }

    fn start(&mut self, uninstall: bool) {
        self.stage = Stage::Working;
        self.progress = 0.0;
        self.did_uninstall = uninstall;
        self.expected = if uninstall {
            4.0 + self.remove_settings as u8 as f32
        } else {
            4.0 + (self.opt.replace_legacy && self.legacy.is_some()) as u8 as f32 + self.opt.shortcut as u8 as f32 + self.opt.launch as u8 as f32
        };
        if !uninstall && self.legacy.is_some() && !self.opt.replace_legacy {
            if let Some(d) = self.legacy.as_ref().and_then(|l| l.exe.parent()) {
                self.opt.dir = d.to_string_lossy().into_owned();
            }
        }
        let (log, result, opt, remove_settings) = (self.log.clone(), self.result.clone(), self.opt.clone(), self.remove_settings);
        let dir = self.existing.as_ref().map(|e| e.dir.clone()).unwrap_or_else(|| PathBuf::from(self.opt.dir.trim()));
        std::thread::spawn(move || {
            let r = if uninstall { do_uninstall(&dir, remove_settings, &log) } else { do_install(&opt, &log) };
            *result.lock().unwrap() = Some(r);
        });
    }

    fn top(&mut self, ui: &mut Ui, full: Rect, t: f32) {
        let ctx = ui.ctx().clone();
        let bar = Rect::from_min_size(full.min, vec2(full.width(), 64.0));
        if ui.interact(bar, egui::Id::new("move"), Sense::drag()).drag_started() {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        let mark = Rect::from_min_size(full.min + vec2(24.0, 22.0), vec2(30.0, 30.0));
        ui.painter().image(self.logo.id(), mark, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        let r = theme::text(ui, pos2(mark.right() + 10.0, mark.center().y + 1.0), Align2::LEFT_CENTER, "AuraWin", theme::head(17.0), Color32::WHITE);
        theme::text(ui, pos2(r.right() + 9.0, mark.center().y + 1.0), Align2::LEFT_CENTER, VERSION, theme::body(13.0), theme::SOFT);

        let c = pos2(full.right() - 42.0, full.top() + 38.0);
        let (close, ink) = round_button(ui, c, "close", "Close");
        let st = Stroke::new(1.8_f32, ink);
        ui.painter().line_segment([c + vec2(-5.0, -5.0), c + vec2(5.0, 5.0)], st);
        ui.painter().line_segment([c + vec2(-5.0, 5.0), c + vec2(5.0, -5.0)], st);
        let m = c - vec2(46.0, 0.0);
        let (music, ink) = round_button(ui, m, "music", if self.music_on { "Turn the music off" } else { "Turn the music on" });
        for i in 0..4 {
            let h = if self.music_on { 3.0 + 4.5 * (0.5 + 0.5 * (t * (2.1 + i as f32 * 0.6) + i as f32 * 1.7).sin()) } else { 1.5 };
            let x = m.x - 6.0 + i as f32 * 4.0;
            ui.painter().line_segment([pos2(x, m.y - h), pos2(x, m.y + h)], Stroke::new(2.0_f32, if self.music_on { ink } else { theme::FAINT }));
        }
        if music {
            self.music_on = !self.music_on;
            if self.music_on { music::start() } else { music::stop() }
        }
        let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        if (close || esc) && self.stage != Stage::Working {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn welcome(&mut self, ui: &mut Ui, full: Rect, t: f32, accent: Color32) {
        let ctx = ui.ctx().clone();
        let x = full.center().x;
        let y = full.top();
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter)) && ctx.memory(|m| m.focused().is_none());
        let fade = |from: f32| ((t - from) / 0.7).clamp(0.0, 1.0);
        let main = Rect::from_center_size(pos2(x, y + 392.0), vec2(262.0, 54.0));
        if self.uninstall_mode {
            headline(ui, pos2(x, y + 196.0), "Remove AuraWin?", theme::heavy(56.0), None, fade(0.2));
            theme::text(ui, pos2(x, y + 262.0), Align2::CENTER_CENTER, "Your settings stay on this PC, unless you delete them too.", theme::body(15.0), theme::SOFT);
            let w = check_width(ui, "Delete my settings too");
            check(ui, pos2(x - w / 2.0, y + 312.0), &mut self.remove_settings, "Delete my settings too", accent);
            if theme::button(ui, main, "Remove AuraWin", Kind::Primary, accent, 16.0) {
                self.start(true);
            }
            if link(ui, pos2(x, y + 450.0), Align2::CENTER_CENTER, "Keep it") {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            return;
        }
        headline(ui, pos2(x, y + 158.0), "Your music,", theme::heavy(62.0), None, fade(0.2));
        headline(ui, pos2(x, y + 228.0), "all around you", theme::heavy(62.0), Some(t), fade(0.6));
        let (line, label) = match (&self.legacy, &self.existing) {
            (Some(l), _) => (format!("AuraWin {} is on this PC. Your settings will be kept.", l.version).replace("  ", " "), "Update AuraWin"),
            (None, Some(e)) if e.version == VERSION => ("This version is already installed. You can install it again or remove it.".into(), "Install again"),
            (None, Some(e)) => (format!("Updates {} to {VERSION}. Your settings will be kept.", e.version), "Update AuraWin"),
            _ => ("A light round your screen that moves with whatever is playing.".into(), "Install AuraWin"),
        };
        theme::text(ui, pos2(x, y + 292.0), Align2::CENTER_CENTER, &line, theme::body(15.0), Color32::from_rgb(200, 206, 220));
        if self.legacy.is_some() && self.can_overwrite {
            let r = Rect::from_center_size(pos2(x, y + 332.0), vec2(360.0, 36.0));
            theme::segments(ui, r, "how", &mut self.opt.replace_legacy, &[(true, "Uninstall it first"), (false, "Overwrite it")], accent);
        }
        if theme::button(ui, main, label, Kind::Primary, accent, 16.0) || enter {
            self.start(false);
        }
        let labels = ["Start with Windows", "Start menu shortcut", "Open when finished"];
        let widths: Vec<f32> = labels.iter().map(|l| check_width(ui, l)).collect();
        let mut cx = x - (widths.iter().sum::<f32>() + 2.0 * 32.0) / 2.0;
        for (i, on) in [&mut self.opt.autostart, &mut self.opt.shortcut, &mut self.opt.launch].into_iter().enumerate() {
            check(ui, pos2(cx, y + 456.0), on, labels[i], accent);
            cx += widths[i] + 32.0;
        }
        let fy = y + 503.0;
        if self.existing.is_some() {
            if link(ui, pos2(x, fy), Align2::CENTER_CENTER, "Remove AuraWin") {
                self.uninstall_mode = true;
            }
        } else if self.legacy.is_some() && !self.opt.replace_legacy {
            theme::text(ui, pos2(x, fy), Align2::CENTER_CENTER, "Goes into the same folder. No administrator needed.", theme::body(13.0), theme::SOFT);
        } else if self.edit_folder {
            let at = Rect::from_center_size(pos2(x, fy), vec2(460.0, 32.0));
            ui.new_child(egui::UiBuilder::new().max_rect(at)).put(at, egui::TextEdit::singleline(&mut self.opt.dir).font(theme::body(13.0)).margin(egui::Margin::symmetric(10.0, 8.0)));
        } else {
            let s = format!("Installs to {}", self.opt.dir);
            let w = ui.fonts(|f| f.layout_no_wrap(s.clone(), theme::body(13.0), theme::TEXT)).size().x;
            let left = x - (w + 62.0) / 2.0;
            theme::text(ui, pos2(left, fy), Align2::LEFT_CENTER, &s, theme::body(13.0), theme::SOFT);
            if link(ui, pos2(left + w + 12.0, fy), Align2::LEFT_CENTER, "Change") {
                self.edit_folder = true;
            }
        }
    }

    fn working(&mut self, ui: &mut Ui, full: Rect, t: f32) {
        let c = full.center();
        let title = match (self.did_uninstall, self.legacy.is_some() || self.existing.is_some()) {
            (true, _) => "Removing",
            (false, true) => "Updating",
            (false, false) => "Installing",
        };
        headline(ui, c + vec2(0.0, -26.0), title, theme::heavy(62.0), Some(t), 1.0);
        let line = self.log.lock().unwrap().last().cloned().unwrap_or_default();
        theme::text(ui, c + vec2(0.0, 40.0), Align2::CENTER_CENTER, &line, theme::body(15.0), Color32::from_rgb(200, 206, 220));
    }

    fn finished(&mut self, ui: &mut Ui, full: Rect, t: f32, accent: Color32) {
        let ctx = ui.ctx().clone();
        let (x, y) = (full.center().x, full.top());
        let failed = match &*self.result.lock().unwrap() {
            Some(Err(e)) => Some(e.clone()),
            _ => None,
        };
        let (title, line) = match (&failed, self.did_uninstall, self.opt.launch) {
            (Some(e), _, _) => ("That didn't work", e.clone()),
            (None, true, _) => ("AuraWin is gone", "Thanks for trying it.".into()),
            (None, false, true) => ("Now play something", "AuraWin is running. Its icon is next to the clock.".into()),
            (None, false, false) => ("All set", "You'll find AuraWin in the Start menu.".into()),
        };
        headline(ui, pos2(x, y + 212.0), title, theme::heavy(60.0), if failed.is_some() { None } else { Some(t) }, 1.0);
        let g = ui.fonts(|f| f.layout(line, theme::body(15.0), Color32::from_rgb(200, 206, 220), 640.0));
        ui.painter().galley(pos2(x - g.size().x / 2.0, y + 270.0), g, Color32::WHITE);
        let main = Rect::from_center_size(pos2(x, y + 372.0), vec2(220.0, 54.0));
        if failed.is_some() {
            if theme::button(ui, main, "Try again", Kind::Primary, accent, 16.0) {
                *self.result.lock().unwrap() = None;
                self.log.lock().unwrap().clear();
                self.stage = Stage::Welcome;
            }
            return;
        }
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if theme::button(ui, main, "Done", Kind::Primary, accent, 16.0) || enter {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if !self.did_uninstall && link(ui, pos2(x, y + 432.0), Align2::CENTER_CENTER, "Open the settings") {
            let dir = PathBuf::from(self.opt.dir.trim());
            let _ = std::process::Command::new(dir.join("aurawin.exe")).arg("--settings").current_dir(&dir).spawn();
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

impl eframe::App for App {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        music::stop();
        self.light.0.lock().unwrap().stop = true;
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = std::fs::remove_dir_all(&self.temp);
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let t = ctx.input(|i| i.time) as f32;
        ctx.request_repaint_after(std::time::Duration::from_millis(16));
        if self.stage == Stage::Working {
            let done = self.result.lock().unwrap().is_some();
            let steps = self.log.lock().unwrap().len() as f32;
            let goal = if done { 1.0 } else { (steps / self.expected).min(0.9) };
            // never faster than about two seconds in all, so the light can be seen going round
            let dt = ctx.input(|i| i.stable_dt).min(0.05);
            self.progress = (self.progress + dt * 0.5).min(goal);
            if done && self.progress >= 1.0 {
                self.stage = Stage::Finished;
            }
        }
        let ppp = ctx.pixels_per_point();
        let mut plain = false;
        {
            let mut st = self.light.0.lock().unwrap();
            st.tiles = vec![tile(ppp, (self.stage == Stage::Working).then_some(self.progress))];
            plain |= st.error.is_some();
            if let Some(f) = st.frames.remove("setup") {
                drop(st);
                let img = egui::ColorImage::from_rgba_premultiplied([f.w, f.h], &f.rgba);
                let soft = blurred(&f);
                for (slot, name, img) in [(&mut self.picture, "light", img), (&mut self.bloom, "bloom", soft)] {
                    match slot {
                        Some(h) => h.set(img, egui::TextureOptions::LINEAR),
                        None => *slot = Some(ctx.load_texture(name, img, egui::TextureOptions::LINEAR)),
                    }
                }
            }
        }
        let accent = Color32::from_rgb(158, 212, 255); // the ice blue of the logo
        egui::CentralPanel::default().frame(egui::Frame::none().fill(Color32::from_rgb(6, 7, 11))).show(ctx, |ui| {
            let full = ui.max_rect();
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            if plain {
                plain_edge(ui.painter(), full, t);
            }
            for tex in [&self.bloom, &self.picture].into_iter().flatten() {
                ui.painter().image(tex.id(), full, uv, Color32::WHITE);
            }
            self.top(ui, full, t);
            match self.stage {
                Stage::Welcome => self.welcome(ui, full, t, accent),
                Stage::Working => self.working(ui, full, t),
                Stage::Finished => self.finished(ui, full, t, accent),
            }
        });
    }
}

/// The window needs OpenGL. Where that is missing (some virtual machines), ask with a plain Windows box instead of doing nothing.
fn without_window() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    let uninstall = std::env::args().any(|a| a == "--uninstall");
    let log = Arc::new(Mutex::new(Vec::new()));
    unsafe {
        let q = if uninstall { w!("Remove AuraWin from this PC? Your settings are kept.") } else { w!("Install AuraWin? An older version is replaced and your settings are kept.") };
        if MessageBoxW(None, q, w!("AuraWin Setup"), MB_YESNO | MB_ICONQUESTION) != IDYES {
            return;
        }
        let dir = installed().map(|e| e.dir).unwrap_or_else(default_dir);
        let r = if uninstall {
            do_uninstall(&dir, false, &log)
        } else {
            let opt = Options { dir: dir.to_string_lossy().into_owned(), shortcut: true, autostart: config::load().launch_at_login, launch: true, replace_legacy: true };
            do_install(&opt, &log)
        };
        let text = wide(&match r {
            Ok(()) => "Done.".to_string(),
            Err(e) => e,
        });
        MessageBoxW(None, PCWSTR(text.as_ptr()), w!("AuraWin Setup"), MB_OK);
    }
}

fn main() {
    unsafe {
        let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size(SIZE).with_resizable(false).with_decorations(false).with_icon(theme::icon()).with_title("AuraWin Setup"),
        centered: true,
        ..Default::default()
    };
    let r = eframe::run_native(
        "AuraWin Setup",
        options,
        Box::new(|cc| {
            theme::install(&cc.egui_ctx);
            Ok(Box::new(App::new(&cc.egui_ctx)))
        }),
    );
    if r.is_err() {
        without_window();
    }
    clear_left_over();
}
