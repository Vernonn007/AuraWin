//! The light's behaviour: smoothing of the audio, bass flash, flow, pull-away when quiet, colour palette. A port of the
//! plugin's pipeline, which itself follows the Windows app.
use crate::config::Profile;

pub const BANDS: usize = 64;

/// What the music is doing right now.
#[derive(Clone, Copy)]
pub struct Snapshot {
    pub spectrum: [f32; BANDS],
    pub bass_peak: f32,
    pub level: f32,
}


pub fn rgb_to_hls(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let maxc = r.max(g).max(b);
    let minc = r.min(g).min(b);
    let l = (minc + maxc) / 2.0;
    if minc == maxc {
        return (0.0, l, 0.0);
    }
    let s = if l <= 0.5 { (maxc - minc) / (maxc + minc) } else { (maxc - minc) / (2.0 - maxc - minc) };
    let rc = (maxc - r) / (maxc - minc);
    let gc = (maxc - g) / (maxc - minc);
    let bc = (maxc - b) / (maxc - minc);
    let h = if r == maxc {
        bc - gc
    } else if g == maxc {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    ((h / 6.0).rem_euclid(1.0), l, s)
}

fn hue_channel(m1: f32, m2: f32, hue: f32) -> f32 {
    let hue = hue.rem_euclid(1.0);
    if hue < 1.0 / 6.0 {
        m1 + (m2 - m1) * hue * 6.0
    } else if hue < 0.5 {
        m2
    } else if hue < 2.0 / 3.0 {
        m1 + (m2 - m1) * (2.0 / 3.0 - hue) * 6.0
    } else {
        m1
    }
}

pub fn hls_to_rgb(h: f32, l: f32, s: f32) -> (f32, f32, f32) {
    if s == 0.0 {
        return (l, l, l);
    }
    let m2 = if l <= 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let m1 = 2.0 * l - m2;
    (hue_channel(m1, m2, h + 1.0 / 3.0), hue_channel(m1, m2, h), hue_channel(m1, m2, h - 1.0 / 3.0))
}

const DEFAULT_PALETTE: [[u8; 3]; 4] = [[0x00, 0xE5, 0xFF], [0x7C, 0x5C, 0xFF], [0xFF, 0x4F, 0xA3], [0xFF, 0xB3, 0x47]];
pub const RAINBOW: [[u8; 3]; 4] = [[0xFF, 0x4F, 0x81], [0xFF, 0xB3, 0x47], [0xB7, 0xF3, 0x4A], [0x35, 0xD6, 0xC5]];

/// Four related hues from a text, for when a track has no artwork.
pub fn palette_from_text(seed: &str) -> [[u8; 3]; 4] {
    let mut hash: u32 = 2166136261;
    for b in seed.bytes() {
        hash ^= b as u32;
        hash = hash.wrapping_mul(16777619);
    }
    let base = (hash % 360) as f32 / 360.0;
    let mut out = [[0u8; 3]; 4];
    for i in 0..4 {
        let (r, g, b) = hls_to_rgb((base + i as f32 * 0.11).rem_euclid(1.0), 0.5, 0.82);
        out[i] = [(r * 255.0).round() as u8, (g * 255.0).round() as u8, (b * 255.0).round() as u8];
    }
    out
}

/// The profile's sliders in the scale the renderer uses (the Windows app's 0..1 sliders map to 0..1.43 here).
#[derive(Clone)]
pub struct Look {
    pub saturation: f32,
    pub glow: f32,
    pub reactivity: f32,
    pub bass: f32,
    pub vocals: f32,
    pub thickness: f32,
    pub idle: f32,
    pub beat_punch: f32,
    pub speed: f32,
    pub roundness: f32,
    pub haze: f32,
    pub bumps: f32,
    pub length: f32,
    pub bass_strength: f32,
    pub pull_back: f32,
}

const K: f32 = 1.0 / 0.7;

impl Look {
    pub fn from(p: &Profile) -> Look {
        Look {
            saturation: p.saturation as f32 * K,
            glow: p.glow as f32 * K,
            reactivity: p.reactivity as f32 * K,
            bass: p.bass_sensitivity as f32 * K,
            vocals: p.vocal_sensitivity as f32 * K,
            thickness: p.halo_thickness as f32 * K,
            idle: p.halo_idle as f32 * K,
            beat_punch: p.halo_beat_punch as f32 * K,
            speed: p.halo_speed as f32 * K,
            roundness: p.halo_roundness as f32 * K,
            haze: p.halo_haze as f32 * K,
            bumps: p.halo_bumps as f32 * K,
            length: p.halo_length as f32,
            bass_strength: p.bass_flash_strength as f32,
            pull_back: p.halo_pull_back as f32,
        }
    }
}

pub struct Visual {
    smoothed: [f32; BANDS],
    halo_raw: [f32; BANDS],
    halo_peak: [f32; BANDS],
    pub halo_spectrum: [f32; BANDS],
    body: f32,
    presence: f32,
    slow_bass: f32,
    beat: f32,
    flow: f32,
    flow_v: f32,
    pub retract: f32,
    return_started: Option<f64>,
    return_from: f32,
    pub audio_level: f32,
    last_music: f64,
    pub flash: f32,
    pub beat_out: f32,
    pub flow_out: f32,
    /// One stretch of light: where its middle is (in rounds, not wrapped) and how much of the edge it covers.
    pub stretch_at: f64,
    pub stretch_len: f32,
    stretch_v: f32,
    drive_slow: f32,
    // palette transition
    pal_current: [[f32; 3]; 4],
    pal_start: [[f32; 3]; 4],
    pal_target: [[f32; 3]; 4],
    pal_time: f64,
    pal_init: bool,
}

impl Visual {
    pub fn new(now: f64) -> Visual {
        Visual {
            smoothed: [0.0; BANDS],
            halo_raw: [0.0; BANDS],
            halo_peak: [0.2; BANDS],
            halo_spectrum: [0.0; BANDS],
            body: 0.0,
            presence: 0.0,
            slow_bass: 0.0,
            beat: 0.0,
            flow: 0.0,
            flow_v: 0.02,
            retract: 0.0,
            return_started: None,
            return_from: 0.0,
            audio_level: 0.0,
            last_music: now,
            flash: 0.0,
            beat_out: 0.0,
            flow_out: 0.0,
            stretch_at: 8.0,
            stretch_len: 0.3,
            stretch_v: 0.0,
            drive_slow: 0.0,
            pal_current: [[0.0; 3]; 4],
            pal_start: [[0.0; 3]; 4],
            pal_target: [[0.0; 3]; 4],
            pal_time: now,
            pal_init: false,
        }
    }

        /// Should the light be shown right now (the "While playing" setting)?
    pub fn wanted(&self, always: bool, playing: Option<(bool, f64)>, now: f64) -> bool {
        if always {
            return true;
        }
        if let Some((is_playing, age)) = playing {
            if age < 6.0 {
                return is_playing;
            }
        }
        now - self.last_music < 4.0
    }

    pub fn update(&mut self, dt: f32, now: f64, audio: &Snapshot, s: &Look, target: [[f32; 3]; 4]) {
        // palette transition
        if !self.pal_init {
            self.pal_current = target;
            self.pal_start = target;
            self.pal_target = target;
            self.pal_time = now;
            self.pal_init = true;
        } else if target != self.pal_target {
            self.pal_start = self.pal_current;
            self.pal_target = target;
            self.pal_time = now;
        }
        let t = (((now - self.pal_time) / 1.5) as f32).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        for i in 0..4 {
            for c in 0..3 {
                self.pal_current[i][c] = self.pal_start[i][c] + (self.pal_target[i][c] - self.pal_start[i][c]) * t;
            }
        }

        // level
        let attack = if audio.level > self.audio_level { 0.55 } else { 0.16 };
        self.audio_level += (audio.level - self.audio_level) * attack;
        let spectrum_max = audio.spectrum.iter().cloned().fold(0.0f32, f32::max);
        let music_active = self.audio_level.max(spectrum_max) > 0.03;
        if music_active {
            self.last_music = now;
        }
        let silence = (now - self.last_music).max(0.0);
        // wait 1 s of quiet, then pull into the edge in about a second
        let t = (((silence - 1.0) / 1.2) as f32).clamp(0.0, 1.0);
        let target_retract = t * t * (3.0 - 2.0 * t);
        if target_retract >= self.retract {
            self.retract = target_retract;
            self.return_started = None;
        } else {
            if self.return_started.is_none() {
                self.return_started = Some(now);
                self.return_from = self.retract;
            }
            let progress = (((now - self.return_started.unwrap()) / 0.4) as f32).min(1.0);
            let eased = 1.0 - (1.0 - progress).powi(3);
            self.retract = target_retract.max(self.return_from * (1.0 - eased));
            if progress >= 1.0 {
                self.return_started = None;
            }
        }

        let band_gain = 0.70 + 0.40 * s.reactivity;
        for i in 0..BANDS {
            let level = audio.spectrum[i];
            let band_scale = if i < 12 {
                1.0 + s.bass * 0.20
            } else if i < 44 {
                1.0 + s.vocals
            } else {
                1.0
            };
            let target = (level * band_gain * band_scale).clamp(0.0, 1.0);
            let rate = if target > self.smoothed[i] { 18.0 } else if music_active { 4.0 } else { 1.6 };
            self.smoothed[i] += (target - self.smoothed[i]) * (dt * rate).min(1.0);
            // every band is levelled against its own recent peak, so the highs move as much as the bass
            self.halo_peak[i] = level.max(self.halo_peak[i] * (-dt / 6.0).exp()).max(0.06);
            let halo_target = if music_active {
                ((level / self.halo_peak[i]) * (0.45 + 0.5 * s.reactivity).min(1.0)).min(1.0)
            } else {
                0.0
            };
            let halo_rate = if halo_target > self.halo_raw[i] { 60.0 } else { 6.0 };
            self.halo_raw[i] += (halo_target - self.halo_raw[i]) * (1.0 - (-dt * halo_rate).exp());
        }
        // two passes of a 5-tap blur so the bands merge into soft flowing blobs
        let mut src = self.halo_raw;
        for _ in 0..2 {
            let mut out = [0.0f32; BANDS];
            for i in 0..BANDS {
                let at = |j: isize| src[j.clamp(0, BANDS as isize - 1) as usize];
                let i = i as isize;
                out[i as usize] = (at(i - 2) + 4.0 * at(i - 1) + 6.0 * at(i) + 4.0 * at(i + 1) + at(i + 2)) / 16.0;
            }
            src = out;
        }
        self.halo_spectrum = src;

        let bass = self.smoothed[..12].iter().sum::<f32>() / 12.0;
        let top = bass.max(audio.bass_peak);
        let onset = (top - self.slow_bass).max(0.0);
        self.slow_bass += (top - self.slow_bass) * (dt * 3.5).min(1.0);
        let hit = (onset * 6.0 * (0.25 + 1.5 * s.bass)).min(1.0);
        self.flash = (self.flash * (-dt * 9.0).exp()).max(hit);
        let beat_release = if music_active { 7.0 } else { 2.6 };
        self.beat = (self.beat * (-dt * beat_release).exp()).max(hit);
        self.body += (self.audio_level - self.body) * (dt * 6.0).min(1.0);
        self.presence += ((self.body * 4.0).min(1.0) - self.presence) * (dt * 3.0).min(1.0);
        let drive = (0.35 * self.body * s.reactivity * 1.4 + 0.65 * self.beat * (0.4 + 0.6 * s.beat_punch)).clamp(0.0, 1.0);
        let flow_target = 0.010 + s.speed * 2.0 * (0.012 + 0.08 * drive);
        self.flow_v += (flow_target - self.flow_v) * (1.0 - (-dt * 2.0).exp());
        self.flow = (self.flow + self.flow_v * dt).rem_euclid(1.0);

        // One stretch, as in the Windows app: it grows quickly on the beat and shrinks slowly; it speeds up when the music is
        // busier than it was lately, and slows or slips back a little when it is calmer (that is the pull-back setting).
        let speed = s.speed / K * 2.0;
        let punch = s.beat_punch / K;
        let kick = if hit > 0.25 && hit >= self.flash { hit * dt * 10.0 } else { 0.0 };
        let busy = (0.20 * self.body * s.reactivity / K * 1.4 + 0.80 * self.beat * (0.4 + 0.6 * punch)).clamp(0.0, 1.0);
        let (shortest, longest) = (0.22, 0.35 + 0.65 * s.length);
        let breathe = 0.03 * (now * 0.7).sin() as f32;
        let length = (shortest + (longest - shortest) * busy + breathe).clamp(shortest, longest);
        self.stretch_len = (self.stretch_len + kick * 0.18 * punch).min(longest.max(self.stretch_len));
        let rate = if length > self.stretch_len { 8.0 } else { 2.0 };
        self.stretch_len += (length - self.stretch_len) * (1.0 - (-dt * rate).exp());
        let change = busy - self.drive_slow;
        self.drive_slow += change * (dt * 0.5).min(1.0);
        let swing = if change > 0.0 { change * 0.30 * speed } else { change * s.pull_back };
        let v = (0.010 + speed * (0.020 + 0.130 * busy) + swing).max(-0.07 * s.pull_back);
        self.stretch_v += kick * 0.06 * punch * speed;
        self.stretch_v += (v - self.stretch_v) * (1.0 - (-dt * 2.5).exp());
        self.stretch_at = (self.stretch_at + (self.stretch_v * dt) as f64).max(0.0);

        self.beat_out = self.beat;
        self.flow_out = self.flow;
    }

    /// The renderer works the middle of the stretch out of the time and the speed; this is the time that puts it where it should be.
    pub fn stretch_clock(&self, speed: f32) -> f32 {
        (self.stretch_at / (0.03 + speed as f64 * 0.12)) as f32
    }

    /// The four colours as the shader wants them: saturated and lifted with the loudness.
    pub fn colors(&self, s: &Look, single: bool) -> [f32; 16] {
        let mut out = [0.0f32; 16];
        for i in 0..4 {
            let c = self.pal_current[i];
            let (r, g, b) = self.rendered(c, s, single);
            out[i * 4] = r;
            out[i * 4 + 1] = g;
            out[i * 4 + 2] = b;
            out[i * 4 + 3] = 1.0;
        }
        out
    }

    fn rendered(&self, c: [f32; 3], s: &Look, single: bool) -> (f32, f32, f32) {
        let (r8, g8, b8) = (c[0].round(), c[1].round(), c[2].round());
        if single {
            return (r8 / 255.0, g8 / 255.0, b8 / 255.0);
        }
        let (h, lightness, sat) = rgb_to_hls(r8 / 255.0, g8 / 255.0, b8 / 255.0);
        if r8.max(g8).max(b8) - r8.min(g8).min(b8) < 16.0 {
            return (r8 / 255.0, g8 / 255.0, b8 / 255.0);
        }
        let saturation = s.saturation;
        let mut sat = (sat * saturation).clamp(0.0, 1.0).max((saturation * 0.4).clamp(0.45, 0.85));
        if saturation > 2.5 {
            sat += (1.0 - sat) * ((saturation - 2.5) / 1.07).min(1.0);
        }
        let lightness = lightness.clamp(0.42, 0.62);
        let lift = 0.08 + 0.20 * self.audio_level.min(1.0);
        let (r, g, b) = hls_to_rgb(h, lightness, sat);
        (
            (((r + (1.0 - r) * lift) * 255.0).round() / 255.0).clamp(0.0, 1.0),
            (((g + (1.0 - g) * lift) * 255.0).round() / 255.0).clamp(0.0, 1.0),
            (((b + (1.0 - b) * lift) * 255.0).round() / 255.0).clamp(0.0, 1.0),
        )
    }
}

pub const FALLBACK_PALETTE: [[u8; 3]; 4] = DEFAULT_PALETTE;

/// Colours of a palette sampled round its loop (so three colours also fill four slots smoothly).
pub fn sample_palette(colors: &[[f32; 3]], position: f32) -> [f32; 3] {
    if colors.is_empty() {
        return [0.0, 229.0, 255.0];
    }
    if colors.len() == 1 {
        return colors[0];
    }
    let p = position.rem_euclid(1.0) * colors.len() as f32;
    let left = p as usize % colors.len();
    let right = (left + 1) % colors.len();
    let t = p - p.floor();
    let mut out = [0.0; 3];
    for c in 0..3 {
        out[c] = colors[left][c] + (colors[right][c] - colors[left][c]) * t;
    }
    out
}

/// The four colours the light should be heading for, from the colour mode of a display.
pub fn target_palette(
    mode: crate::config::ColorMode,
    album: [[u8; 3]; 4],
    sample_count: i32,
    single: [u8; 3],
) -> [[f32; 3]; 4] {
    use crate::config::ColorMode::*;
    let f = |c: [u8; 3]| [c[0] as f32, c[1] as f32, c[2] as f32];
    match mode {
        SingleColor => [f(single); 4],
        Rainbow => [f(RAINBOW[0]), f(RAINBOW[1]), f(RAINBOW[2]), f(RAINBOW[3])],
        AlbumArtSolid => [f(album[0]); 4],
        AlbumArtGradient => {
            let n = sample_count.clamp(3, 4) as usize;
            let list: Vec<[f32; 3]> = album[..n].iter().map(|c| f(*c)).collect();
            [
                sample_palette(&list, 0.0),
                sample_palette(&list, 0.25),
                sample_palette(&list, 0.5),
                sample_palette(&list, 0.75),
            ]
        }
    }
}
