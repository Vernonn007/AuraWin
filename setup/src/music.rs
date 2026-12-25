//! The installer's music and what it sounds like at any moment.
//! A soft, slow ambient pad made on the spot (no audio file inside the installer): four chords of detuned sines with a
//! few distant bell notes and a little reverb, 32 seconds long, built so that the end joins the start with no click.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_LOOP, SND_MEMORY, SND_PURGE};

const SR: usize = 16000;
const SECS: usize = 32;
const N: usize = SR * SECS;

static WAV: OnceLock<Vec<u8>> = OnceLock::new();

/// Every frequency is rounded to a whole number of cycles per loop, so the loop point is seamless.
fn q(f: f32) -> f32 {
    (f * SECS as f32).round() / SECS as f32
}

fn synth() -> Vec<u8> {
    let tau = std::f32::consts::TAU;
    // Am9, Fmaj7, Cmaj7, G6/9: low root, fifth/third, then upper colour
    let chords: [[f32; 5]; 4] = [
        [110.0, 164.81, 261.63, 392.0, 493.88],
        [87.31, 130.81, 220.0, 329.63, 392.0],
        [130.81, 196.0, 246.94, 329.63, 587.33],
        [98.0, 146.83, 246.94, 329.63, 440.0],
    ];
    let mut dry = vec![0f32; N];
    for (c, notes) in chords.iter().enumerate() {
        for (k, &base) in notes.iter().enumerate() {
            let f0 = q(base);
            let trem = (5 + k) as f32 / SECS as f32; // whole cycles per loop
            let gain = if k == 0 { 0.9 } else { 0.55 };
            for (det, amp) in [(0.0f32, 1.0f32), (0.25, 0.7)] {
                let f = f0 + det;
                for n in 0..N {
                    let t = n as f32 / SR as f32;
                    let x = (t - 8.0 * c as f32).rem_euclid(SECS as f32) / 16.0;
                    if x >= 1.0 {
                        continue;
                    }
                    let w = (std::f32::consts::PI * x).sin().powi(2);
                    let ph = tau * f * t;
                    let v = ph.sin() + 0.32 * (2.0 * ph).sin() + 0.1 * (3.0 * ph).sin();
                    let tr = 0.8 + 0.2 * (tau * trem * t + k as f32).sin();
                    dry[n] += v * amp * gain * w * tr * 0.05;
                }
            }
        }
    }
    // distant bells
    let pitches = [880.0f32, 1046.5, 1174.7, 1318.5, 1568.0];
    let mut seed: u32 = 12345;
    let mut next = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (seed >> 8) as f32 / 16777216.0
    };
    let mut onset = 1.0f32;
    while onset < SECS as f32 {
        let f = q(pitches[(next() * pitches.len() as f32) as usize % pitches.len()]);
        let start = (onset * SR as f32) as usize;
        for i in 0..(5 * SR) {
            let t = i as f32 / SR as f32;
            let env = (-t * 1.1).exp() * (1.0 - (-t * 60.0).exp());
            let v = (tau * f * t).sin() + 0.25 * (tau * 2.0 * f * t).sin();
            dry[(start + i) % N] += v * env * 0.035;
        }
        onset += 2.2 + next() * 2.4;
    }
    // reverb: run two loops so the tail is already in place at the start of the second, keep the second
    let delays = [565usize, 587, 541, 516];
    let mut bufs: Vec<Vec<f32>> = delays.iter().map(|&d| vec![0.0; d]).collect();
    let mut pos = [0usize; 4];
    let mut out = vec![0f32; N];
    for n in 0..(2 * N) {
        let x = dry[n % N];
        let mut wet = 0.0;
        for j in 0..4 {
            let y = bufs[j][pos[j]];
            bufs[j][pos[j]] = x + y * 0.84;
            pos[j] = (pos[j] + 1) % delays[j];
            wet += y;
        }
        if n >= N {
            out[n - N] = x * 0.7 + wet * 0.16;
        }
    }
    let peak = out.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let scale = 0.30 / peak;
    let mut pcm = Vec::with_capacity(N * 2);
    for v in out {
        pcm.extend_from_slice(&(((v * scale).clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    // WAV header: mono, 16-bit
    let mut wav = Vec::with_capacity(44 + pcm.len());
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&((36 + pcm.len()) as u32).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&(SR as u32).to_le_bytes());
    wav.extend_from_slice(&((SR * 2) as u32).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    wav.extend_from_slice(&pcm);
    wav
}

/// How the music looks: 64 bands, every 40 ms of the loop.
const HOP: usize = SR / 25;
static SHAPE: OnceLock<Vec<[f32; 64]>> = OnceLock::new();
static BEGUN: Mutex<Option<Instant>> = Mutex::new(None);

fn analyse(wav: &[u8]) -> Vec<[f32; 64]> {
    let pcm: Vec<f32> = wav[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect();
    const W: usize = 1024;
    let window: Vec<f32> = (0..W).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / W as f32).cos()).collect();
    // 64 pitches from 70 Hz to 3.2 kHz, each measured with a Goertzel filter
    let coef: Vec<f32> = (0..64).map(|b| 2.0 * (std::f32::consts::TAU * 70.0 * (3200.0f32 / 70.0).powf(b as f32 / 63.0) / SR as f32).cos()).collect();
    let mut out = Vec::with_capacity(pcm.len() / HOP);
    let mut peak = [1e-6f32; 64];
    for f in 0..pcm.len() / HOP {
        let mut bands = [0.0f32; 64];
        for (b, c) in coef.iter().enumerate() {
            let (mut s1, mut s2) = (0.0f32, 0.0f32);
            for (i, w) in window.iter().enumerate() {
                let s0 = pcm[(f * HOP + i) % pcm.len()] * w + c * s1 - s2;
                s2 = s1;
                s1 = s0;
            }
            bands[b] = (s1 * s1 + s2 * s2 - c * s1 * s2).max(0.0).sqrt();
            peak[b] = peak[b].max(bands[b]);
        }
        out.push(bands);
    }
    let top = peak.iter().cloned().fold(0.0f32, f32::max);
    for bands in out.iter_mut() {
        for (b, v) in bands.iter_mut().enumerate() {
            *v = (*v / (0.6 * peak[b] + 0.4 * top)).sqrt().min(1.0);
        }
    }
    out
}

/// The bands right now (they go on when the music is muted), or None until the music is ready.
pub fn now() -> Option<[f32; 64]> {
    let shape = SHAPE.get()?;
    let t = (*BEGUN.lock().unwrap())?.elapsed().as_secs_f64() * 25.0;
    let (i, f) = (t as usize, t.fract() as f32);
    let (a, b) = (&shape[i % shape.len()], &shape[(i + 1) % shape.len()]);
    let mut out = [0.0f32; 64];
    for k in 0..64 {
        out[k] = a[k] + (b[k] - a[k]) * f;
    }
    Some(out)
}

static WANTED: AtomicBool = AtomicBool::new(false);

/// Builds the pad (in the background, a fraction of a second) and starts looping it.
pub fn start() {
    WANTED.store(true, Ordering::SeqCst);
    std::thread::spawn(|| {
        let wav = WAV.get_or_init(synth);
        if WANTED.load(Ordering::SeqCst) {
            unsafe {
                let _ = PlaySoundW(PCWSTR(wav.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_LOOP);
            }
        }
        *BEGUN.lock().unwrap() = Some(Instant::now());
        SHAPE.get_or_init(|| analyse(wav));
    });
}

pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    unsafe {
        let _ = PlaySoundW(PCWSTR::null(), None, SND_PURGE);
    }
}
