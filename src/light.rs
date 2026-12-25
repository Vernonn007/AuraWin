//! The real light, drawn small: the same renderer as the overlay, into pictures for the settings window (a live miniature of
//! every display) and the installer (the light round its own window). It runs on its own thread, so the window never waits.
use crate::config::{self, HaloMode, NotchMode, Profile};
use crate::gpu::{Gpu, Params};
use crate::visual::{target_palette, Look, Snapshot, Visual, BANDS};
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, PartialEq)]
pub struct Tile {
    pub id: String,
    pub w: u32,
    pub h: u32,
    /// Real width of the display in pixels (1.0 scale when it equals `w`).
    pub real_w: f32,
    pub profile: Profile,
    /// Fixed length of the stretch (the installer's progress) instead of following the music.
    pub length: Option<f32>,
}

pub struct Frame {
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct State {
    pub tiles: Vec<Tile>,
    pub album: Option<[[u8; 3]; 4]>,
    pub samples: i32,
    pub paused: bool,
    pub stop: bool,
    pub frames: HashMap<String, Frame>,
    pub error: Option<String>,
    /// 0..1, how hard the music is hitting (for the window's own accents)
    pub beat: f32,
}

#[derive(Clone)]
pub struct Light(pub Arc<Mutex<State>>);

/// A made-up song for when nothing is playing: a kick on every beat, off-beat hats and a wandering voice.
pub fn demo(t: f64) -> Snapshot {
    let beat = t * 104.0 / 60.0;
    let kick = (-(beat.fract()) * 5.5).exp() as f32;
    let hat = (-((beat + 0.5).fract()) * 9.0).exp() as f32;
    let swell = (0.62 + 0.38 * (t * 0.45).sin()) as f32;
    let mut spectrum = [0.0f32; BANDS];
    for (i, v) in spectrum.iter_mut().enumerate() {
        let x = i as f32;
        let tt = t as f32;
        *v = if i < 12 {
            0.16 + 0.8 * kick * (1.0 - x / 20.0)
        } else if i < 44 {
            let voice = 26.0 + 9.0 * (tt * 0.9).sin() + 4.0 * (tt * 2.3).sin();
            let g = (-((x - voice) / 5.0).powi(2)).exp();
            0.12 + 0.66 * g * swell + 0.12 * (x * 0.9 + tt * 3.1).sin().abs()
        } else {
            0.08 + 0.5 * hat * (0.6 + 0.4 * (x * 1.7).sin())
        };
    }
    Snapshot { spectrum, bass_peak: 0.2 + 0.75 * kick, level: 0.35 + 0.4 * kick }
}

pub fn params(p: &Profile, look: &Look, v: &Visual, now: f64, scale: f32) -> Params {
    let mut notch = [0.0f32; 4];
    let mut radius = p.notch_radius as f32 * scale;
    // `scale` = picture width / display width. The notch app isn't in the miniature, so Auto shows a typical pill.
    let shape = match p.notch_mode {
        NotchMode::Off => None,
        NotchMode::Manual => Some((p.notch_width as f32, p.notch_top as f32, p.notch_height as f32)),
        NotchMode::Auto if p.notch_behind => None,
        NotchMode::Auto => Some((330.0, 8.0, 38.0)),
    };
    if let Some((nw, top, nh)) = shape {
        if nh > 0.5 {
            let gap = p.notch_gap as f32;
            let half = nw / 2.0 + gap;
            let t = if top < 0.5 { -200.0 } else { top - gap };
            notch = [-half * scale, t * scale, half * scale, (top + nh + gap) * scale];
            radius += gap * scale;
        }
    }
    let c = config::parse_hex(&p.bass_flash_hex);
    Params {
        edge_inset: p.edge_inset as f32 * scale,
        corner_radius: p.corner_radius as f32 * scale,
        thickness: look.thickness,
        glow: look.glow,
        haze: look.haze,
        bumps: look.bumps,
        reactivity: look.reactivity,
        flow: v.flow_out,
        stretch: if p.halo_mode == HaloMode::OneStretch { 1.0 } else { 0.0 },
        length: v.stretch_len,
        now: if p.halo_mode == HaloMode::OneStretch { v.stretch_clock(look.speed) } else { now as f32 },
        speed: look.speed,
        roundness: look.roundness,
        beat: v.beat_out * look.beat_punch,
        bass: look.bass,
        idle: look.idle,
        retract: v.retract,
        notch,
        sparkles: if p.halo_shimmer { 1.0 } else { 0.0 },
        notch_radius: radius,
        bass_rgb: [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0],
        bass_strength: if p.bass_flash_on { look.bass_strength } else { 0.0 },
    }
}

struct Slot {
    ctx: *mut c_void,
    w: u32,
    h: u32,
    visual: Visual,
    bits: Vec<u8>,
}

impl Light {
    /// `source` gives the music at a time in seconds; `ready` is called after every new set of pictures.
    pub fn start(
        dir: Option<std::path::PathBuf>,
        fps: f64,
        mut source: impl FnMut(f64) -> Snapshot + Send + 'static,
        ready: impl Fn() + Send + 'static,
    ) -> Light {
        let light = Light(Arc::new(Mutex::new(State { samples: 4, ..Default::default() })));
        let shared = light.0.clone();
        let _ = std::thread::Builder::new().name("light".into()).spawn(move || {
            let gpu = match &dir {
                Some(d) => Gpu::load_in(d),
                None => Gpu::load(),
            };
            let gpu = match gpu {
                Ok(g) => g,
                Err(e) => {
                    shared.lock().unwrap().error = Some(e);
                    ready();
                    return;
                }
            };
            let begun = Instant::now();
            let mut last = Instant::now();
            let mut slots: HashMap<String, Slot> = HashMap::new();
            loop {
                let (tiles, album, samples, paused, stop) = {
                    let s = shared.lock().unwrap();
                    (s.tiles.clone(), s.album, s.samples, s.paused, s.stop)
                };
                if stop {
                    break;
                }
                if paused || tiles.is_empty() {
                    std::thread::sleep(Duration::from_millis(60));
                    last = Instant::now();
                    continue;
                }
                let frame_started = Instant::now();
                let dt = last.elapsed().as_secs_f32().clamp(0.001, 0.05);
                last = Instant::now();
                let now = begun.elapsed().as_secs_f64();
                let snap = source(now);
                let mut done = Vec::new();
                let mut beat = 0.0f32;
                for t in &tiles {
                    if slots.get(&t.id).map(|s| (s.w, s.h) != (t.w, t.h)).unwrap_or(false) {
                        if let Some(old) = slots.remove(&t.id) {
                            gpu.destroy(old.ctx);
                        }
                    }
                    if !slots.contains_key(&t.id) {
                        match gpu.create(t.w, t.h) {
                            Ok(ctx) => {
                                let mut visual = Visual::new(now);
                                visual.retract = 1.0; // comes in from the edge
                                slots.insert(t.id.clone(), Slot { ctx, w: t.w, h: t.h, visual, bits: vec![0; (t.w * t.h * 4) as usize] });
                            }
                            Err(e) => {
                                shared.lock().unwrap().error = Some(e);
                                ready();
                                return;
                            }
                        }
                    }
                    let slot = slots.get_mut(&t.id).unwrap();
                    let p = &t.profile;
                    let look = Look::from(p);
                    let target = target_palette(p.color_mode, album.unwrap_or(crate::visual::FALLBACK_PALETTE), samples, config::parse_hex(&p.single_color_hex));
                    slot.visual.update(dt, now, &snap, &look, target);
                    beat = beat.max(slot.visual.beat_out);
                    let scale = t.w as f32 / t.real_w.max(1.0);
                    let mut prm = params(p, &look, &slot.visual, now, scale);
                    if let Some(l) = t.length {
                        prm.length = l;
                    }
                    if prm.notch[3] > 0.0 {
                        prm.notch[0] += t.w as f32 / 2.0;
                        prm.notch[2] += t.w as f32 / 2.0;
                    }
                    let colors = slot.visual.colors(&look, p.color_mode == config::ColorMode::SingleColor);
                    if gpu.draw(slot.ctx, slot.bits.as_mut_ptr(), t.w, t.h, &prm, &colors, &slot.visual.halo_spectrum) < 0 {
                        shared.lock().unwrap().error = Some(gpu.last_error());
                        ready();
                        return;
                    }
                    let mut rgba = slot.bits.clone();
                    for px in rgba.chunks_exact_mut(4) {
                        px.swap(0, 2);
                    }
                    done.push((t.id.clone(), Frame { w: t.w as usize, h: t.h as usize, rgba }));
                }
                {
                    let mut s = shared.lock().unwrap();
                    s.beat = beat;
                    for (id, f) in done {
                        s.frames.insert(id, f);
                    }
                }
                ready();
                let spent = frame_started.elapsed().as_secs_f64();
                std::thread::sleep(Duration::from_secs_f64((1.0 / fps - spent).max(0.002)));
            }
            for (_, s) in slots {
                gpu.destroy(s.ctx);
            }
        });
        light
    }
}
