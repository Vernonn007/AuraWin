//! Loopback capture of whatever is playing on the default output device (WASAPI loopback), turned into a
//! 64-band spectrum. Follows the default device when it is switched.
use realfft::{RealFftPlanner, RealToComplex};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub use crate::visual::{Snapshot, BANDS};
const FFT_SIZE: usize = 2048;

pub struct Shared {
    pub spectrum: [f32; BANDS],
    pub bass_peak: f32,
    pub level: f32,
    pub last_data: Instant,
    pub error: Option<String>,
}

pub struct Capture {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl Capture {
    pub fn start() -> Capture {
        let shared = Arc::new(Mutex::new(Shared {
            spectrum: [0.0; BANDS],
            bass_peak: 0.0,
            level: 0.0,
            last_data: Instant::now(),
            error: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        {
            let shared = shared.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("audio".into())
                .spawn(move || supervisor(shared, stop))
                .ok();
        }
        Capture { shared, stop }
    }

    /// Latest values; when no audio has arrived for a moment (nothing is playing, so Windows sends no packets) everything reads as silence.
    pub fn snapshot(&self) -> Snapshot {
        let mut s = self.shared.lock().unwrap();
        let stale = s.last_data.elapsed() > Duration::from_millis(250);
        let out = if stale {
            Snapshot { spectrum: [0.0; BANDS], bass_peak: 0.0, level: 0.0 }
        } else {
            Snapshot { spectrum: s.spectrum, bass_peak: s.bass_peak, level: s.level }
        };
        s.bass_peak = 0.0;
        s.level = 0.0;
        out
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

fn supervisor(shared: Arc<Mutex<Shared>>, stop: Arc<AtomicBool>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    while !stop.load(Ordering::SeqCst) {
        if let Err(e) = run_once(&shared, &stop) {
            shared.lock().unwrap().error = Some(e.to_string());
        }
        for _ in 0..10 {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

fn default_id(enumerator: &IMMDeviceEnumerator) -> windows::core::Result<String> {
    unsafe {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = device.GetId()?;
        let text = id.to_string().unwrap_or_default();
        CoTaskMemFree(Some(id.0 as *const _));
        Ok(text)
    }
}

/// Listens to the default output device until it is switched, unplugged or fails.
fn run_once(shared: &Arc<Mutex<Shared>>, stop: &Arc<AtomicBool>) -> windows::core::Result<()> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let my_id = default_id(&enumerator)?;
        let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
        let format = client.GetMixFormat()?;
        let sample_rate = (*format).nSamplesPerSec as f32;
        let channels = ((*format).nChannels as usize).max(1);
        let bits = (*format).wBitsPerSample;
        let tag = (*format).wFormatTag;
        let is_float = bits == 32 && (tag == 3 || tag == 0xFFFE);
        // 200 ms buffer, shared mode, loopback = "what is being played"
        client.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, 2_000_000, 0, format, None)?;
        let capture: IAudioCaptureClient = client.GetService()?;
        client.Start()?;
        shared.lock().unwrap().error = None;
        let mut dsp = Dsp::new(sample_rate);
        let mut ticks = 0u32;
        let result = (|| -> windows::core::Result<()> {
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
                ticks += 1;
                if ticks % 100 == 0 {
                    match default_id(&enumerator) {
                        Ok(id) if id != my_id => return Ok(()),
                        Err(_) => return Ok(()),
                        _ => {}
                    }
                }
                loop {
                    let packet = capture.GetNextPacketSize()?;
                    if packet == 0 {
                        break;
                    }
                    let mut data: *mut u8 = std::ptr::null_mut();
                    let mut frames = 0u32;
                    let mut flags = 0u32;
                    capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                    let silent = flags & 0x2 != 0; // AUDCLNT_BUFFERFLAGS_SILENT
                    let mut peak = 0.0f32;
                    for f in 0..frames as usize {
                        let mut sum = 0.0f32;
                        if !silent {
                            for c in 0..channels {
                                let i = f * channels + c;
                                let v = if is_float {
                                    *(data as *const f32).add(i)
                                } else if bits == 16 {
                                    *(data as *const i16).add(i) as f32 / 32768.0
                                } else {
                                    *(data as *const i32).add(i) as f32 / 2147483648.0
                                };
                                sum += v;
                                peak = peak.max(v.abs()); // the loudest channel, like a level meter
                            }
                        }
                        dsp.push(sum / channels as f32, shared);
                    }
                    capture.ReleaseBuffer(frames)?;
                    if let Ok(mut s) = shared.lock() {
                        s.level = s.level.max(peak);
                        s.last_data = Instant::now();
                    }
                }
            }
            Ok(())
        })();
        let _ = client.Stop();
        CoTaskMemFree(Some(format as *const _));
        result
    }
}

struct Dsp {
    sample_rate: f32,
    ring: Vec<f32>,
    pos: usize,
    fresh: usize,
    hann: Vec<f32>,
    band_peak: [f32; BANDS],
    fft: Arc<dyn RealToComplex<f32>>,
    input: Vec<f32>,
    output: Vec<realfft::num_complex::Complex<f32>>,
}

impl Dsp {
    fn new(sample_rate: f32) -> Dsp {
        let mut planner = RealFftPlanner::<f32>::new();
        let fft = planner.plan_fft_forward(FFT_SIZE);
        let output = fft.make_output_vec();
        let hann = (0..FFT_SIZE)
            .map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (FFT_SIZE as f32 - 1.0)).cos())
            .collect();
        Dsp {
            sample_rate,
            ring: vec![0.0; FFT_SIZE],
            pos: 0,
            fresh: 0,
            hann,
            band_peak: [0.0; BANDS],
            fft,
            input: vec![0.0; FFT_SIZE],
            output,
        }
    }

    fn push(&mut self, sample: f32, shared: &Arc<Mutex<Shared>>) {
        self.ring[self.pos] = sample;
        self.pos = (self.pos + 1) % FFT_SIZE;
        self.fresh += 1;
        if self.fresh >= 1024 {
            self.fresh = 0;
            self.compute(shared);
        }
    }

    fn compute(&mut self, shared: &Arc<Mutex<Shared>>) {
        for i in 0..FFT_SIZE {
            self.input[i] = self.ring[(self.pos + i) % FFT_SIZE] * self.hann[i];
        }
        if self.fft.process(&mut self.input, &mut self.output).is_err() {
            return;
        }
        let bin_hz = self.sample_rate / FFT_SIZE as f32;
        let f_min = 40.0f32;
        let f_max = 16000.0f32.min(self.sample_rate / 2.0 - 1.0);
        let mut bands = [0.0f32; BANDS];
        for band in 0..BANDS {
            let f0 = f_min * (f_max / f_min).powf(band as f32 / BANDS as f32);
            let f1 = f_min * (f_max / f_min).powf((band + 1) as f32 / BANDS as f32);
            let k0 = ((f0 / bin_hz).floor() as usize).max(1);
            let k1 = ((f1 / bin_hz).ceil() as usize).max(k0 + 1).min(FFT_SIZE / 2 - 1);
            let mut magnitude = 0.0f32;
            for k in k0..=k1 {
                magnitude = magnitude.max(self.output[k].norm());
            }
            magnitude *= 4.0 / FFT_SIZE as f32;
            magnitude *= (1.0 + (f0 + f1) * 0.5 / 1500.0).powf(0.6);
            self.band_peak[band] = magnitude.max(self.band_peak[band] * 0.99);
            let normalized = (magnitude / self.band_peak[band].max(1e-5)).min(1.0);
            let sensitivity = if (12..44).contains(&band) { 0.27 } else { 0.36 };
            bands[band] = normalized.powf(1.3) * (magnitude / sensitivity).min(1.0);
        }
        let bass = bands[..12].iter().cloned().fold(0.0f32, f32::max);
        if let Ok(mut s) = shared.lock() {
            s.spectrum = bands;
            s.bass_peak = s.bass_peak.max(bass);
        }
    }
}
