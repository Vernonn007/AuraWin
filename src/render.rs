//! The render thread: owns the overlay windows (one per display, each with its own profile), runs the audio-to-visual pipeline
//! each frame and draws the light.
use crate::audio::Capture;
use crate::config::{self, HaloMode, NotchMode, Profile, Settings};
use crate::gpu::{Gpu, Params};
use crate::media::Shared as Media;
use crate::notch::Tracker;
use crate::overlay::{monitors, Monitor, Overlay};
use crate::visual::{palette_from_text, target_palette, Look, Visual, FALLBACK_PALETTE};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows::Win32::UI::WindowsAndMessaging::*;

pub struct Control {
    pub quit: AtomicBool,
    pub settings: Mutex<Arc<Settings>>,
}

struct Screen {
    overlay: Overlay,
    visual: Visual,
    tracker: Tracker,
    capture_visible: Option<bool>,
}

pub fn run(control: Arc<Control>, media: Media) {
    unsafe {
        timeBeginPeriod(1);
    }
    let gpu = match Gpu::load() {
        Ok(g) => g,
        Err(e) => {
            log(&format!("renderer unavailable: {e}"));
            unsafe {
                timeEndPeriod(1);
            }
            return;
        }
    };
    let audio = Capture::start();
    let started = Instant::now();
    let mut screens: Vec<Screen> = Vec::new();
    let mut last_monitor_scan = Instant::now() - Duration::from_secs(10);
    let mut last_settings_check = Instant::now();
    let mut settings_mtime: Option<SystemTime> = config::modified();
    let mut last_order = Instant::now();
    let mut last_frame = Instant::now();
    let mut last_tick = Instant::now();
    let mut applied = {
        let s = control.settings.lock().unwrap().clone();
        crate::sysprefs::apply(&s);
        (s.launch_at_login, s.prefer_high_performance_gpu)
    };

    while !control.quit.load(Ordering::SeqCst) {
        pump_messages();

        // pick up changes made in the settings window
        if last_settings_check.elapsed() > Duration::from_millis(400) {
            last_settings_check = Instant::now();
            let m = config::modified();
            if m != settings_mtime {
                settings_mtime = m;
                let fresh = config::load();
                if (fresh.launch_at_login, fresh.prefer_high_performance_gpu) != applied {
                    crate::sysprefs::apply(&fresh);
                    applied = (fresh.launch_at_login, fresh.prefer_high_performance_gpu);
                }
                *control.settings.lock().unwrap() = Arc::new(fresh);
            }
        }
        let settings: Arc<Settings> = control.settings.lock().unwrap().clone();

        if last_monitor_scan.elapsed() > Duration::from_secs(1) {
            last_monitor_scan = Instant::now();
            sync_monitors(&mut screens, &gpu, started.elapsed().as_secs_f64());
        }

        let frame_time = 1.0 / settings.effective_fps();
        let since = last_frame.elapsed().as_secs_f64();
        if since < frame_time {
            std::thread::sleep(Duration::from_secs_f64((frame_time - since).min(0.004)));
            continue;
        }
        last_frame = Instant::now();
        let now = started.elapsed().as_secs_f64();
        let dt = (last_tick.elapsed().as_secs_f32()).clamp(0.001, 0.05);
        last_tick = Instant::now();

        let snapshot = audio.snapshot();
        #[cfg(feature = "shots")]
        let snapshot = if snapshot.level > 0.0 { snapshot } else { crate::light::demo(now) };
        let (album, playing) = {
            let m = media.lock().unwrap();
            let album = match (&m.palette, m.track.is_empty()) {
                (Some(p), _) => *p,
                (None, false) => palette_from_text(&m.track),
                (None, true) => FALLBACK_PALETTE,
            };
            let playing = match (m.playing, m.playing_time) {
                (Some(p), Some(t)) => Some((p, t.elapsed().as_secs_f64())),
                _ => None,
            };
            (album, playing)
        };
        let always = settings.display_mode == config::DisplayMode::Always;

        // keep the light under the notch app's window (so its pill covers it) and above everything else
        let reorder = last_order.elapsed() > Duration::from_millis(250);
        if reorder {
            last_order = Instant::now();
        }
        let any_wanted;
        {
            let mut wanted_any = false;
            for sc in screens.iter_mut() {
                let profile = settings.profile(&sc.overlay.monitor.name);
                let look = Look::from(&profile);
                let target = target_palette(
                    profile.color_mode,
                    album,
                    settings.color_sample_count,
                    config::parse_hex(&profile.single_color_hex),
                );
                sc.visual.update(dt, now, &snapshot, &look, target);
                let want = profile.enabled && sc.visual.retract < 0.999 && sc.visual.wanted(always, playing, now);
                if !want {
                    sc.overlay.hide();
                    continue;
                }
                wanted_any = true;
                if sc.capture_visible != Some(settings.show_in_capture) {
                    sc.overlay.set_capture_visible(settings.show_in_capture);
                    sc.capture_visible = Some(settings.show_in_capture);
                }
                draw_screen(sc, &gpu, &profile, &look, now, reorder);
            }
            any_wanted = wanted_any;
        }
        if !any_wanted {
            std::thread::sleep(Duration::from_millis(30)); // nothing to draw: wake rarely
        }
    }
    audio.stop();
    for sc in screens.iter() {
        if !sc.overlay.ctx.is_null() {
            gpu.destroy(sc.overlay.ctx);
        }
    }
    drop(screens);
    unsafe {
        timeEndPeriod(1);
    }
}

fn draw_screen(sc: &mut Screen, gpu: &Gpu, p: &Profile, look: &Look, now: f64, reorder: bool) {
    let auto = p.notch_mode == NotchMode::Auto;
    let fenn = if auto { find_notch_app(&p.notch_app_name) } else { None };
    if reorder {
        match fenn {
            Some(f) => {
                unsafe {
                    let _ = SetWindowPos(f, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
                sc.overlay.place_under(f);
            }
            None => sc.overlay.raise(),
        }
    }
    if sc.overlay.ctx.is_null() {
        match gpu.create(sc.overlay.monitor.w as u32, sc.overlay.monitor.h as u32) {
            Ok(c) => sc.overlay.ctx = c,
            Err(e) => {
                log(&e);
                return;
            }
        }
    }
    sc.overlay.show();

    // cut-out for the notch / pill
    let mon = sc.overlay.monitor.clone();
    let mut notch = [0.0f32; 4];
    let mut radius = p.notch_radius as f32;
    let mut hide = false;
    match p.notch_mode {
        NotchMode::Off => sc.tracker.reset(),
        NotchMode::Manual => {
            sc.tracker.reset();
            let attached = p.notch_top < 0.5;
            let top = p.notch_top as f32;
            let left = (mon.w as f32 - p.notch_width as f32) / 2.0;
            if p.notch_height > 0.5 {
                notch = [left, if attached { -200.0 } else { top }, left + p.notch_width as f32, top + p.notch_height as f32];
            }
        }
        NotchMode::Auto => {
            let mouse = unsafe {
                let mut pt = windows::Win32::Foundation::POINT::default();
                let _ = GetCursorPos(&mut pt);
                (pt.x >= mon.x && pt.x < mon.x + mon.w).then_some((pt.y - mon.y) as f32)
            };
            let strip_w = mon.w.min(1100) & !1;
            let left = mon.x + (mon.w - strip_w) / 2;
            let cut = sc.tracker.update(now, mouse, &mut |rows| {
                let mut out = [0f32; 8];
                let code = gpu.measure(fenn?.0 as *mut c_void, left, mon.y, strip_w, rows.min(mon.h), &mut out);
                let x0 = (left - mon.x) as f32;
                (code > 0).then(|| crate::notch::Look { rect: [out[0] + x0, out[1], out[2] + x0, out[3]], radius: out[4], known: code == 1 })
            });
            hide = cut.hide;
            if !p.notch_behind {
                if let Some(r) = cut.rect {
                    // a couple of pixels inside the pill: its own edge covers the light there, so no gap shows
                    notch = [r[0] + 2.0, if cut.attached { -200.0 } else { r[1] + 2.0 }, r[2] - 2.0, r[3] - 2.0];
                    if cut.radius > 1.0 {
                        radius = cut.radius;
                    }
                }
            }
        }
    }
    if notch[3] > 0.0 && p.notch_gap > 0.0 {
        let gap = p.notch_gap as f32 * ((notch[3] - notch[1].max(0.0)) / 12.0).min(1.0);
        notch[0] -= gap;
        notch[2] += gap;
        notch[3] += gap;
        if notch[1] >= 1.5 {
            notch[1] -= gap;
        }
        radius += gap;
    }

    let single = p.color_mode == config::ColorMode::SingleColor;
    let colors = sc.visual.colors(look, single);
    let bass = {
        let c = config::parse_hex(&p.bass_flash_hex);
        [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0]
    };
    let params = Params {
        edge_inset: p.edge_inset as f32,
        corner_radius: p.corner_radius as f32,
        thickness: look.thickness,
        glow: look.glow,
        haze: look.haze,
        bumps: look.bumps,
        reactivity: look.reactivity,
        flow: sc.visual.flow_out,
        stretch: if p.halo_mode == HaloMode::OneStretch { 1.0 } else { 0.0 },
        length: sc.visual.stretch_len,
        now: if p.halo_mode == HaloMode::OneStretch { sc.visual.stretch_clock(look.speed) } else { now as f32 },
        speed: look.speed,
        roundness: look.roundness,
        beat: sc.visual.beat_out * look.beat_punch,
        bass: look.bass,
        idle: look.idle,
        retract: sc.visual.retract,
        notch,
        sparkles: if p.halo_shimmer { 1.0 } else { 0.0 },
        notch_radius: radius,
        bass_rgb: bass,
        bass_strength: if p.bass_flash_on { look.bass_strength } else { 0.0 },
    };
    let (w, h) = (mon.w as u32, mon.h as u32);
    let hr = gpu.draw(sc.overlay.ctx, sc.overlay.bits, w, h, &params, &colors, &sc.visual.halo_spectrum);
    if hr < 0 {
        log(&format!("frame failed (HRESULT {:08X}): {}", hr as u32, gpu.last_error()));
        gpu.destroy(sc.overlay.ctx);
        sc.overlay.ctx = std::ptr::null_mut();
        return;
    }
    sc.overlay.present(if hide { 0 } else { 255 });
}

/// The notch app's window: by its name if one is set, otherwise Fenn.
fn find_notch_app(name: &str) -> Option<HWND> {
    let name = name.trim();
    if name.is_empty() {
        return unsafe { FindWindowW(w!("Window Class"), w!("Fenn")).ok().filter(|h| !h.0.is_null()) };
    }
    struct Search {
        needle: String,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        let search = &mut *(data.0 as *mut Search);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut title = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut title) as usize;
        let mut class = [0u16; 256];
        let m = GetClassNameW(hwnd, &mut class) as usize;
        let text = format!("{} {}", String::from_utf16_lossy(&title[..n]), String::from_utf16_lossy(&class[..m])).to_lowercase();
        if text.contains(&search.needle) {
            search.found = Some(hwnd);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut search = Search { needle: name.to_lowercase(), found: None };
    unsafe {
        let _ = EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize));
    }
    search.found
}

fn sync_monitors(screens: &mut Vec<Screen>, gpu: &Gpu, now: f64) {
    let live = monitors();
    screens.retain_mut(|s| {
        let keep = live.iter().any(|m| *m == s.overlay.monitor);
        if !keep && !s.overlay.ctx.is_null() {
            gpu.destroy(s.overlay.ctx);
            s.overlay.ctx = std::ptr::null_mut();
        }
        keep
    });
    for m in live {
        if !screens.iter().any(|s| s.overlay.monitor == m) {
            let mon: Monitor = m;
            match Overlay::new(mon) {
                Ok(o) => screens.push(Screen { overlay: o, visual: Visual::new(now), tracker: Tracker::new(), capture_visible: None }),
                Err(e) => log(&e),
            }
        }
    }
}

fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

pub fn log(text: &str) {
    let dir = std::env::var_os("APPDATA").map(std::path::PathBuf::from).unwrap_or_default().join("AuraWin");
    let _ = std::fs::create_dir_all(&dir);
    let line = format!("{}\n", text);
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("aurawin-rs.log")) {
        let _ = f.write_all(line.as_bytes());
    }
}
