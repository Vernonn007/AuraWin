//! Windows media-session information (what the system media controls show): playing or not, and the album art colours.
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::core::Interface;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};

#[derive(Default)]
pub struct MediaInfo {
    /// Some(true) = playing, Some(false) = paused/stopped, None = no media session known.
    pub playing: Option<bool>,
    pub playing_time: Option<Instant>,
    pub palette: Option<[[u8; 3]; 4]>,
    pub track: String,
}

pub type Shared = Arc<Mutex<MediaInfo>>;

pub fn start() -> Shared {
    let shared: Shared = Arc::new(Mutex::new(MediaInfo::default()));
    let thread_shared = shared.clone();
    std::thread::Builder::new()
        .name("media".into())
        .spawn(move || run(thread_shared))
        .ok();
    shared
}

fn run(shared: Shared) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut last_key = String::new();
    let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
    loop {
        if manager.is_none() {
            manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.join()).ok();
        }
        let result = match &manager {
            Some(m) => poll(m, &shared, &mut last_key),
            None => Err(windows::core::Error::from_hresult(windows::core::HRESULT(-1))),
        };
        match result {
            Ok(()) => {}
            Err(_) => {
                let mut m = shared.lock().unwrap();
                m.playing = None;
            }
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn poll(manager: &GlobalSystemMediaTransportControlsSessionManager, shared: &Shared, last_key: &mut String) -> windows::core::Result<()> {
    let session = match manager.GetCurrentSession() {
        Ok(s) => s,
        Err(_) => {
            let mut m = shared.lock().unwrap();
            m.playing = None;
            return Ok(());
        }
    };
    let status = session.GetPlaybackInfo()?.PlaybackStatus()?;
    {
        let mut m = shared.lock().unwrap();
        m.playing = Some(status == Status::Playing);
        m.playing_time = Some(Instant::now());
    }
    let props = session.TryGetMediaPropertiesAsync()?.join()?;
    let key = format!("{}|{}", props.Title()?, props.Artist()?);
    if key != *last_key {
        *last_key = key.clone();
        let palette = fetch_palette(&props).ok();
        let mut m = shared.lock().unwrap();
        m.track = key;
        m.palette = palette;
    }
    Ok(())
}

fn fetch_palette(
    props: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> windows::core::Result<[[u8; 3]; 4]> {
    let thumb = props.Thumbnail()?;
    let stream = thumb.OpenReadAsync()?.join()?;
    let size = stream.Size()? as u32;
    if size == 0 || size > 20_000_000 {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(-1)));
    }
    let input: IInputStream = stream.cast()?;
    let reader = DataReader::CreateDataReader(&input)?;
    reader.LoadAsync(size)?.join()?;
    let mut bytes = vec![0u8; size as usize];
    reader.ReadBytes(&mut bytes)?;
    palette_from_image(&bytes).ok_or_else(|| windows::core::Error::from_hresult(windows::core::HRESULT(-1)))
}

/// Four representative colours of an image: a small k-means on the saturated, mid-bright pixels.
pub fn palette_from_image(bytes: &[u8]) -> Option<[[u8; 3]; 4]> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let mut samples: Vec<[f32; 3]> = Vec::new();
    for y in 0..48u32 {
        let sy = (((y as f32 + 0.5) * h as f32 / 48.0) as u32).min(h - 1);
        for x in 0..48u32 {
            let sx = (((x as f32 + 0.5) * w as f32 / 48.0) as u32).min(w - 1);
            let p = img.get_pixel(sx, sy).0;
            if p[3] < 128 {
                continue;
            }
            let (r, g, b) = (p[0] as f32, p[1] as f32, p[2] as f32);
            let hi = r.max(g).max(b);
            let lo = r.min(g).min(b);
            let brightness = (r + g + b) / 3.0;
            let saturation = if hi > 0.0 { (hi - lo) / hi } else { 0.0 };
            if brightness < 12.0 || brightness > 248.0 || (saturation < 0.08 && (brightness < 40.0 || brightness > 210.0)) {
                continue;
            }
            samples.push([r, g, b]);
        }
    }
    if samples.len() < 4 {
        samples = vec![[128.0; 3]; 4];
    }
    let dist = |a: &[f32; 3], b: &[f32; 3]| (0..3).map(|c| (a[c] - b[c]) * (a[c] - b[c])).sum::<f32>();
    let count = 4.min(samples.len());
    let mut centers = vec![samples[0]];
    while centers.len() < count {
        let far = samples
            .iter()
            .max_by(|a, b| {
                let da = centers.iter().map(|c| dist(a, c)).fold(f32::MAX, f32::min);
                let db = centers.iter().map(|c| dist(b, c)).fold(f32::MAX, f32::min);
                da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
            })
            .copied()
            .unwrap();
        centers.push(far);
    }
    let mut counts = vec![0usize; count];
    for _ in 0..8 {
        let mut sums = vec![[0.0f32; 3]; count];
        counts = vec![0; count];
        for p in &samples {
            let mut best = 0;
            let mut best_d = f32::MAX;
            for (k, c) in centers.iter().enumerate() {
                let d = dist(p, c);
                if d < best_d {
                    best_d = d;
                    best = k;
                }
            }
            counts[best] += 1;
            for c in 0..3 {
                sums[best][c] += p[c];
            }
        }
        for k in 0..count {
            if counts[k] > 0 {
                for c in 0..3 {
                    centers[k][c] = sums[k][c] / counts[k] as f32;
                }
            }
        }
    }
    let total = counts.iter().sum::<usize>().max(1) as f32;
    let mut ranked: Vec<(f32, [f32; 3])> = Vec::new();
    for k in 0..count {
        if counts[k] == 0 {
            continue;
        }
        let c = centers[k];
        let (_, light, sat) = crate::visual::rgb_to_hls(c[0] / 255.0, c[1] / 255.0, c[2] / 255.0);
        let score = sat * 0.65 + (1.0 - (light - 0.5).abs() * 1.6).max(0.0) * 0.2 + (counts[k] as f32 / total).sqrt() * 0.15;
        ranked.push((score, c));
    }
    ranked.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut colors: Vec<[f32; 3]> = Vec::new();
    for (_, c) in &ranked {
        if colors.iter().all(|e| dist(c, e) >= 1600.0) {
            colors.push(*c);
        }
        if colors.len() == 4 {
            break;
        }
    }
    for (_, c) in &ranked {
        if colors.len() == 4 {
            break;
        }
        colors.push(*c);
    }
    while colors.len() < 4 {
        colors.push(colors.last().copied().unwrap_or([128.0; 3]));
    }
    let mut out = [[0u8; 3]; 4];
    for i in 0..4 {
        for c in 0..3 {
            out[i][c] = colors[i][c].round().clamp(0.0, 255.0) as u8;
        }
    }
    Some(out)
}
