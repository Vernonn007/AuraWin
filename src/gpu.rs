//! The Direct3D 11 compute renderer (aurawin_d3d11_v50.dll, built into the exe). It draws the light into a BGRA
//! premultiplied buffer; this module only loads it and calls it.
use libloading::{Library, Symbol};
use std::ffi::c_void;

type CreateFn = unsafe extern "system" fn(*mut *mut c_void, u32, u32) -> i32;
type DestroyFn = unsafe extern "system" fn(*mut c_void);
type MeasureFn = unsafe extern "system" fn(*mut c_void, i32, i32, i32, i32, *mut f32) -> i32;
type LastErrorFn = unsafe extern "system" fn(*mut u8, u32);
type DrawFn = unsafe extern "system" fn(
    *mut c_void, *mut u8, u32, u32,
    f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32, f32,
    f32, f32, f32, f32, f32, f32, f32,
    f32, f32, f32, f32,
    *const f32, *const f32,
) -> i32;

pub const DLL_NAME: &str = "aurawin_d3d11_v50.dll";
static DLL_BYTES: &[u8] = include_bytes!("../assets/aurawin_d3d11_v50.dll");

pub struct Gpu {
    lib: Library,
}

pub struct Params {
    pub edge_inset: f32,
    pub corner_radius: f32,
    pub thickness: f32,
    pub glow: f32,
    pub haze: f32,
    pub bumps: f32,
    pub reactivity: f32,
    pub flow: f32,
    pub stretch: f32,
    pub length: f32,
    pub now: f32,
    pub speed: f32,
    pub roundness: f32,
    pub beat: f32,
    pub bass: f32,
    pub idle: f32,
    pub retract: f32,
    pub notch: [f32; 4],
    pub sparkles: f32,
    pub notch_radius: f32,
    pub bass_rgb: [f32; 3],
    pub bass_strength: f32,
}

impl Gpu {
    /// The renderer DLL is built into the exe; it is unpacked once to `%LOCALAPPDATA%\\AuraWin\\bin` (and again if it changes).
    pub fn load() -> Result<Gpu, String> {
        let dir = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir).join("AuraWin").join("bin");
        Gpu::load_in(&dir)
    }

    pub fn load_in(dir: &std::path::Path) -> Result<Gpu, String> {
        std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        let path = dir.join(DLL_NAME);
        let same = std::fs::read(&path).map(|b| b == DLL_BYTES).unwrap_or(false);
        if !same {
            std::fs::write(&path, DLL_BYTES).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        }
        let lib = unsafe { Library::new(&path) }.map_err(|e| format!("cannot load {}: {e}", path.display()))?;
        Ok(Gpu { lib })
    }

    pub fn create(&self, w: u32, h: u32) -> Result<*mut c_void, String> {
        unsafe {
            let create: Symbol<CreateFn> = self.lib.get(b"AuraD3D11Create\0").map_err(|e| e.to_string())?;
            let mut ctx: *mut c_void = std::ptr::null_mut();
            let hr = create(&mut ctx, w, h);
            if hr < 0 {
                return Err(format!("Direct3D 11 start failed (HRESULT {:08X}): {}", hr as u32, self.last_error()));
            }
            Ok(ctx)
        }
    }

    pub fn destroy(&self, ctx: *mut c_void) {
        unsafe {
            if let Ok(destroy) = self.lib.get::<DestroyFn>(b"AuraD3D11Destroy\0") {
                destroy(ctx);
            }
        }
    }

    /// Measures the notch app's pill from its own window: out = left, top, right, bottom, corner radius, attached (0/1),
    /// relative to the strip (strip_left, strip_top, strip_w wide, `rows` tall). Returns false when nothing pill-like is visible.
    /// 0: nothing there, 1: a shape with a known outline, 2: something is drawn but its outline can't be told.
    pub fn measure(&self, hwnd: *mut c_void, strip_left: i32, strip_top: i32, strip_w: i32, rows: i32, out: &mut [f32; 8]) -> i32 {
        unsafe {
            match self.lib.get::<MeasureFn>(b"AuraMeasurePill\0") {
                Ok(f) => f(hwnd, strip_left, strip_top, strip_w, rows, out.as_mut_ptr()),
                Err(_) => 0,
            }
        }
    }

    pub fn last_error(&self) -> String {
        unsafe {
            if let Ok(f) = self.lib.get::<LastErrorFn>(b"AuraD3D11LastError\0") {
                let mut buf = [0u8; 512];
                f(buf.as_mut_ptr(), buf.len() as u32);
                let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
                return String::from_utf8_lossy(&buf[..end]).into_owned();
            }
        }
        String::new()
    }

    pub fn draw(
        &self,
        ctx: *mut c_void,
        out: *mut u8,
        w: u32,
        h: u32,
        p: &Params,
        colors: &[f32; 16],
        spectrum: &[f32; 64],
    ) -> i32 {
        unsafe {
            let draw: Symbol<DrawFn> = match self.lib.get(b"AuraD3D11Draw\0") {
                Ok(f) => f,
                Err(_) => return -1,
            };
            draw(
                ctx, out, w, h,
                p.edge_inset, p.corner_radius, p.thickness, p.glow, p.haze, p.bumps, p.reactivity, p.flow, p.stretch,
                p.length, p.now, p.speed, p.roundness, p.beat, p.bass, p.idle, p.retract,
                p.notch[0], p.notch[1], p.notch[2], p.notch[3], 0.0, p.sparkles, p.notch_radius,
                p.bass_rgb[0], p.bass_rgb[1], p.bass_rgb[2], p.bass_strength,
                colors.as_ptr(), spectrum.as_ptr(),
            )
        }
    }
}
