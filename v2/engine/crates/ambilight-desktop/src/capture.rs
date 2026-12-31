use std::sync::Arc;

use ambilight_core::mapping::{MonitorInfo, SamplingLut};
use ambilight_core::scan::LedSampleRect;

#[derive(Clone, Debug, Default)]
pub struct FrameRgb {
    pub w: u32,
    pub h: u32,
    pub full_w: u32,
    pub full_h: u32,
    pub rgb: Vec<u8>,
    /// Full-resolution BGRA, reused across frames. Empty in the non-Windows stub.
    pub bgra: Arc<Vec<u8>>,
    pub pitch: u32,
}

#[derive(Default)]
pub struct CaptureSession {
    last_hash: u64,
    last_keepalive_ms: u64,
    last_frame: Option<FrameRgb>,
    last_backend: &'static str,
    last_error: String,
    black_streak: u8,
    monitor_id: String,
    bgra_scratch: Vec<u8>,
    dxgi_fail_streak: u8,
    dxgi_fail_since_ms: u64,
    dxgi_next_retry_ms: u64,
    dxgi_backoff_ms: u64,
    last_now_ms: u64,
    #[cfg(windows)]
    dxgi: Option<dxgi::DxgiDup>,
    #[cfg(windows)]
    wgc: Option<wgc::WgcCap>,
}

/// ACCESS_LOST / DuplicateOutput retry delays: 100 → 250 → 500 → 1000 ms.
fn next_dxgi_backoff_ms(current: u64) -> u64 {
    match current {
        0 | 100 => 250,
        250 => 500,
        _ => 1000,
    }
}

impl CaptureSession {
    pub fn pause(&mut self, _paused: bool) {
        // Screen capture stays alive. Blackout is only for lock/sleep/display-off.
    }

    pub fn backend(&self) -> &'static str {
        self.last_backend
    }

    pub fn last_frame(&self) -> Option<&FrameRgb> {
        self.last_frame.as_ref()
    }

    pub fn last_error(&self) -> &str {
        &self.last_error
    }

    pub fn grab_monitor(&mut self, mon: &MonitorInfo) -> FrameRgb {
        match self.grab_ex(mon) {
            GrabResult::Frame(frame) => frame,
            GrabResult::NeedFallback => self.fallback_grab(mon),
            GrabResult::Unchanged => self
                .last_frame
                .clone()
                .unwrap_or_else(|| self.fallback_grab(mon)),
        }
    }

    fn fallback_grab(&mut self, mon: &MonitorInfo) -> FrameRgb {
        #[cfg(windows)]
        {
            if self.wgc.is_none() {
                self.wgc = wgc::WgcCap::open(mon);
            }
            if let Some(cap) = self.wgc.as_mut() {
                if let Some(frame) = cap.grab() {
                    if !frame_mostly_black(&frame) {
                        self.last_backend = "wgc";
                        self.last_error.clear();
                        self.last_frame = Some(frame.clone());
                        return frame;
                    }
                    tracing::warn!(
                        monitor = %mon.monitor_stable_id,
                        "WGC returned a black frame; falling back to GDI"
                    );
                    self.wgc = None;
                }
            }
        }
        self.last_backend = "gdi";
        let frame = grab_gdi(mon);
        if frame_mostly_black(&frame) {
            tracing::warn!(
                monitor = %mon.monitor_stable_id,
                "GDI fallback frame is empty/black"
            );
        }
        self.last_frame = Some(frame.clone());
        frame
    }

    fn accept_live_frame(&mut self, backend: &'static str, frame: FrameRgb) -> GrabResult {
        if frame.rgb.is_empty() && frame.bgra.is_empty() {
            self.last_error = format!("{backend} empty frame");
            tracing::warn!(backend, "{}", self.last_error);
            return GrabResult::NeedFallback;
        }
        if frame_mostly_black(&frame) {
            self.black_streak = self.black_streak.saturating_add(1);
            if self.black_streak >= 3 && window_is_active() {
                self.last_error = format!("{backend} identical black frames while a window is active");
                tracing::warn!(backend, streak = self.black_streak, "{}", self.last_error);
                return GrabResult::NeedFallback;
            }
        } else {
            self.black_streak = 0;
        }
        self.last_backend = backend;
        self.last_error.clear();
        self.last_frame = Some(frame.clone());
        GrabResult::Frame(frame)
    }

    fn release_wgc(&mut self) {
        #[cfg(windows)]
        {
            self.wgc = None;
        }
    }

    #[cfg(windows)]
    fn grab_dxgi(&mut self, mon: &MonitorInfo) -> Option<GrabResult> {
        if self.dxgi.is_none() && self.last_now_ms < self.dxgi_next_retry_ms {
            return None;
        }
        if self.dxgi.is_none() {
            match dxgi::DxgiDup::open(mon) {
                Some(dup) => {
                    self.dxgi = Some(dup);
                    self.dxgi_fail_streak = 0;
                }
                None => {
                    self.dxgi_fail_streak = self.dxgi_fail_streak.saturating_add(1);
                    if self.dxgi_fail_since_ms == 0 {
                        self.dxgi_fail_since_ms = self.last_now_ms.max(1);
                    }
                    if self.dxgi_backoff_ms == 0 {
                        self.dxgi_backoff_ms = 100;
                    }
                    self.dxgi_next_retry_ms = self.last_now_ms.saturating_add(self.dxgi_backoff_ms);
                    self.dxgi_backoff_ms = next_dxgi_backoff_ms(self.dxgi_backoff_ms);
                    self.last_error = format!(
                        "DXGI DuplicateOutput failed for {}",
                        mon.monitor_stable_id
                    );
                    if self.dxgi_fail_streak == 1 || self.dxgi_fail_streak % 30 == 0 {
                        tracing::warn!("{}", self.last_error);
                    }
                    return None;
                }
            }
        }
        let grab = self.dxgi.as_mut()?.grab();
        match grab {
            dxgi::Grab::Frame(frame) => Some(self.take_dxgi_frame(mon, frame)),
            dxgi::Grab::Unchanged => {
                self.dxgi_fail_streak = 0;
                self.dxgi_fail_since_ms = 0;
                self.dxgi_next_retry_ms = 0;
                self.dxgi_backoff_ms = 100;
                self.last_backend = "dxgi";
                self.release_wgc();
                Some(GrabResult::Unchanged)
            }
            dxgi::Grab::Lost(reason) => {
                if self.dxgi_fail_since_ms == 0 {
                    self.dxgi_fail_since_ms = self.last_now_ms.max(1);
                }
                self.last_error = reason.clone();
                tracing::warn!(
                    monitor = %mon.monitor_stable_id,
                    error = %reason,
                    "DXGI_ERROR_ACCESS_LOST or grab failure; recreating duplication"
                );
                // DuplicateOutput fails while the lost interface is still alive.
                self.dxgi = None;
                self.release_wgc();
                if self.dxgi_backoff_ms == 0 {
                    self.dxgi_backoff_ms = 100;
                }
                self.dxgi_next_retry_ms = self.last_now_ms.saturating_add(self.dxgi_backoff_ms);
                self.dxgi_backoff_ms = next_dxgi_backoff_ms(self.dxgi_backoff_ms);
                self.dxgi_fail_streak = self.dxgi_fail_streak.saturating_add(1);
                None
            }
        }
    }

    #[cfg(windows)]
    fn take_dxgi_frame(&mut self, mon: &MonitorInfo, frame: FrameRgb) -> GrabResult {
        match self.accept_live_frame("dxgi", frame.clone()) {
            GrabResult::NeedFallback => {
                // Keep the DXGI session. A brief black/empty frame is common on Alt-Tab.
                let fb = self.fallback_grab(mon);
                if !frame_mostly_black(&fb) {
                    return GrabResult::Frame(fb);
                }
                if let Some(prev) = self.last_frame.clone() {
                    if !frame_mostly_black(&prev) {
                        return GrabResult::Frame(prev);
                    }
                }
                self.last_backend = "dxgi";
                self.last_frame = Some(frame.clone());
                GrabResult::Frame(frame)
            }
            other => {
                self.dxgi_fail_streak = 0;
                self.dxgi_fail_since_ms = 0;
                self.release_wgc();
                other
            }
        }
    }

    #[cfg(windows)]
    fn hold_or_fallback(&mut self, mon: &MonitorInfo) -> GrabResult {
        // Alt-Tab / desktop switch: keep the last good frame while DXGI is recreated.
        let failing_ms = if self.dxgi_fail_since_ms == 0 {
            0
        } else {
            self.last_now_ms.saturating_sub(self.dxgi_fail_since_ms)
        };
        if failing_ms < 4000 {
            if let Some(prev) = self.last_frame.clone() {
                if !prev.rgb.is_empty() || !prev.bgra.is_empty() {
                    return GrabResult::Unchanged;
                }
            }
        }
        GrabResult::Frame(self.fallback_grab(mon))
    }

    fn grab_ex(&mut self, mon: &MonitorInfo) -> GrabResult {
        if self.monitor_id != mon.monitor_stable_id {
            self.monitor_id = mon.monitor_stable_id.clone();
            #[cfg(windows)]
            {
                self.dxgi = None;
                self.wgc = None;
            }
            self.last_frame = None;
            self.last_hash = 0;
            self.black_streak = 0;
            self.dxgi_fail_streak = 0;
        }
        #[cfg(windows)]
        {
            if let Some(result) = self.grab_dxgi(mon) {
                return result;
            }
            return self.hold_or_fallback(mon);
        }
        #[cfg(target_os = "macos")]
        {
            self.last_backend = "cg";
            let frame = mac::grab(mon);
            self.last_frame = Some(frame.clone());
            return GrabResult::Frame(frame);
        }
        GrabResult::Frame(self.fallback_grab(mon))
    }

    /// Returns None when the frame is unchanged and keepalive is not due.
    pub fn grab_if_needed(&mut self, mon: &MonitorInfo, now_ms: u64) -> Option<FrameRgb> {
        self.last_now_ms = now_ms;
        match self.grab_ex(mon) {
            GrabResult::Unchanged => {
                let keepalive = now_ms.saturating_sub(self.last_keepalive_ms) >= 150;
                if keepalive {
                    self.last_keepalive_ms = now_ms;
                    self.last_frame.clone()
                } else {
                    None
                }
            }
            GrabResult::NeedFallback => {
                let frame = self.fallback_grab(mon);
                self.last_hash = hash_frame(&frame);
                self.last_keepalive_ms = now_ms;
                Some(frame)
            }
            GrabResult::Frame(frame) => {
                if frame.rgb.is_empty() && frame.bgra.is_empty() {
                    return None;
                }
                let hash = hash_frame(&frame);
                let keepalive = now_ms.saturating_sub(self.last_keepalive_ms) >= 150;
                if hash == self.last_hash && !keepalive {
                    return None;
                }
                self.last_hash = hash;
                self.last_keepalive_ms = now_ms;
                self.last_frame = Some(frame.clone());
                Some(frame)
            }
        }
    }
}

enum GrabResult {
    Frame(FrameRgb),
    Unchanged,
    NeedFallback,
}

fn hash_sparse(rgb: &[u8]) -> u64 {
    let mut h = 1469598103934665603u64;
    let step = (rgb.len() / 1024).max(1);
    let mut i = 0;
    while i < rgb.len() {
        h ^= rgb[i] as u64;
        h = h.wrapping_mul(1099511628211);
        i += step;
    }
    h
}

fn hash_frame(frame: &FrameRgb) -> u64 {
    let mut h = hash_sparse(&frame.rgb);
    if frame.bgra.len() >= 16 {
        let step = (frame.bgra.len() / 2048).max(4);
        let mut i = 0;
        while i + 2 < frame.bgra.len() {
            h ^= frame.bgra[i] as u64;
            h = h.wrapping_mul(1099511628211);
            h ^= frame.bgra[i + 1] as u64;
            h = h.wrapping_mul(1099511628211);
            h ^= frame.bgra[i + 2] as u64;
            h = h.wrapping_mul(1099511628211);
            i += step;
        }
    }
    h ^= (frame.full_w as u64) << 32 | frame.full_h as u64;
    h
}

fn frame_mostly_black(frame: &FrameRgb) -> bool {
    if frame.rgb.len() < 3 && frame.bgra.len() < 4 {
        return true;
    }
    let mut dark = 0u32;
    let mut n = 0u32;
    if frame.rgb.len() >= 3 {
        let step = ((frame.rgb.len() / 3) / 64).max(1) * 3;
        let mut i = 0;
        while i + 2 < frame.rgb.len() {
            let y = frame.rgb[i] as u16 + frame.rgb[i + 1] as u16 + frame.rgb[i + 2] as u16;
            if y <= 12 {
                dark += 1;
            }
            n += 1;
            i += step;
        }
    }
    n > 0 && dark * 100 / n >= 98
}

fn window_is_active() -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        unsafe { !GetForegroundWindow().is_invalid() }
    }
    #[cfg(not(windows))]
    {
        true
    }
}

pub fn sample_lut(lut: &SamplingLut, frames: &[(String, FrameRgb)]) -> Vec<[u8; 3]> {
    sample_lut_cropped(lut, frames, None)
}

pub fn sample_lut_cropped(
    lut: &SamplingLut,
    frames: &[(String, FrameRgb)],
    crop: Option<(u32, u32, u32, u32)>,
) -> Vec<[u8; 3]> {
    let _ = crop;
    let mut out = Vec::with_capacity(lut.leds.len());
    for led in &lut.leds {
        if let Some(rect) = &led.rect {
            if let Some((_, frame)) = frames.iter().find(|(id, _)| id == &rect.monitor_stable_id) {
                out.push(mean_rect(frame, rect));
                continue;
            }
        } else if !led.taps.is_empty() {
            let tap = &led.taps[0];
            if let Some((_, frame)) = frames.iter().find(|(id, _)| id == &tap.monitor_stable_id) {
                let rect = LedSampleRect {
                    monitor_stable_id: tap.monitor_stable_id.clone(),
                    x: tap.px,
                    y: tap.py,
                    w: 1,
                    h: 1,
                };
                out.push(mean_rect(frame, &rect));
                continue;
            }
        }
        out.push([8, 6, 4]);
    }
    out
}

/// Per-channel median. Kept for tests that still describe the old hue-jump failure.
pub fn median_u8(samples: &mut [u8]) -> u8 {
    let n = samples.len();
    if n == 0 {
        return 0;
    }
    let mid = n / 2;
    let (_, m, _) = samples.select_nth_unstable(mid);
    *m
}

/// Linear mean of the zone. Independent R/G/B medians can jump hue on mixed edges.
fn mean_rect(frame: &FrameRgb, rect: &LedSampleRect) -> [u8; 3] {
    let mut rs = [0u8; 256];
    let mut gs = [0u8; 256];
    let mut bs = [0u8; 256];
    let n = collect_rect_samples(frame, rect, &mut rs, &mut gs, &mut bs);
    if n == 0 {
        return [8, 6, 4];
    }
    let mut sr = 0u32;
    let mut sg = 0u32;
    let mut sb = 0u32;
    for i in 0..n {
        sr += rs[i] as u32;
        sg += gs[i] as u32;
        sb += bs[i] as u32;
    }
    let n = n as u32;
    [(sr / n) as u8, (sg / n) as u8, (sb / n) as u8]
}

fn collect_rect_samples(
    frame: &FrameRgb,
    rect: &LedSampleRect,
    rs: &mut [u8; 256],
    gs: &mut [u8; 256],
    bs: &mut [u8; 256],
) -> usize {
    let full_w = frame.full_w.max(frame.w).max(1);
    let full_h = frame.full_h.max(frame.h).max(1);
    let use_bgra = !frame.bgra.is_empty() && frame.pitch >= full_w.saturating_mul(4);
    let fw = if use_bgra { full_w } else { frame.w.max(1) };
    let fh = if use_bgra { full_h } else { frame.h.max(1) };
    let mut x0 = rect.x.min(fw.saturating_sub(1));
    let mut y0 = rect.y.min(fh.saturating_sub(1));
    let mut x1 = rect.x.saturating_add(rect.w).min(fw).max(x0 + 1);
    let mut y1 = rect.y.saturating_add(rect.h).min(fh).max(y0 + 1);
    if !use_bgra {
        x0 = x0.saturating_mul(frame.w.max(1)) / full_w;
        y0 = y0.saturating_mul(frame.h.max(1)) / full_h;
        x1 = x1.saturating_mul(frame.w.max(1)) / full_w;
        y1 = y1.saturating_mul(frame.h.max(1)) / full_h;
        x0 = x0.min(frame.w.saturating_sub(1));
        y0 = y0.min(frame.h.saturating_sub(1));
        x1 = x1.min(frame.w).max(x0 + 1);
        y1 = y1.min(frame.h).max(y0 + 1);
    }
    let rw = x1.saturating_sub(x0).max(1);
    let rh = y1.saturating_sub(y0).max(1);
    let area = rw.saturating_mul(rh).max(1);
    let target = area.clamp(1, 256);
    let stride = ((area as f32 / target as f32).sqrt().ceil() as u32).max(1);
    let mut n = 0usize;
    let mut y = y0;
    while y < y1 && n < 256 {
        let mut x = x0;
        while x < x1 && n < 256 {
            let (r, g, b) = read_rgb(frame, x, y, use_bgra);
            rs[n] = r;
            gs[n] = g;
            bs[n] = b;
            n += 1;
            x = x.saturating_add(stride);
        }
        y = y.saturating_add(stride);
    }
    if n == 0 {
        let (r, g, b) = read_rgb(frame, x0, y0, use_bgra);
        rs[0] = r;
        gs[0] = g;
        bs[0] = b;
        n = 1;
    }
    n
}

fn read_rgb(frame: &FrameRgb, x: u32, y: u32, bgra: bool) -> (u8, u8, u8) {
    if bgra {
        let pitch = frame.pitch as usize;
        let i = y as usize * pitch + x as usize * 4;
        if i + 2 < frame.bgra.len() {
            return (frame.bgra[i + 2], frame.bgra[i + 1], frame.bgra[i]);
        }
    }
    let i = ((y * frame.w + x) * 3) as usize;
    if i + 2 < frame.rgb.len() {
        (frame.rgb[i], frame.rgb[i + 1], frame.rgb[i + 2])
    } else {
        (8, 6, 4)
    }
}

#[cfg(windows)]
mod dxgi {
    use super::FrameRgb;
    use ambilight_core::mapping::MonitorInfo;
    use std::sync::Arc;
    use windows::core::Interface;
    use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN};
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAPPED_SUBRESOURCE,
        D3D11_MAP_READ, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter, IDXGIDevice, IDXGIFactory1, IDXGIOutput, IDXGIOutput1,
        IDXGIOutputDuplication, IDXGIResource, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT,
        DXGI_OUTDUPL_FRAME_INFO, DXGI_OUTPUT_DESC,
    };

    pub enum Grab {
        Frame(FrameRgb),
        Unchanged,
        Lost(String),
    }

    pub struct DxgiDup {
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        dupl: IDXGIOutputDuplication,
        staging: Option<ID3D11Texture2D>,
        staging_w: u32,
        staging_h: u32,
        monitor_id: String,
        last_hash: u64,
        bgra_scratch: Vec<u8>,
        bgra: Arc<Vec<u8>>,
    }

    impl DxgiDup {
        pub fn open(mon: &MonitorInfo) -> Option<Self> {
            match unsafe { open_inner(mon) } {
                Ok(dup) => Some(dup),
                Err(e) => {
                    tracing::warn!(
                        monitor = %mon.monitor_stable_id,
                        error = %e,
                        "DXGI open failed"
                    );
                    None
                }
            }
        }

        pub fn grab(&mut self) -> Grab {
            unsafe { self.grab_inner() }
        }

        unsafe fn grab_inner(&mut self) -> Grab {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match self.dupl.AcquireNextFrame(8, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Grab::Unchanged,
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => {
                    return Grab::Lost(format!("DXGI_ERROR_ACCESS_LOST ({e})"));
                }
                Err(e) => return Grab::Lost(format!("DXGI AcquireNextFrame {e}")),
            }
            if info.LastPresentTime == 0 && info.AccumulatedFrames == 0 {
                let _ = self.dupl.ReleaseFrame();
                return Grab::Unchanged;
            }
            let Some(resource) = resource else {
                let _ = self.dupl.ReleaseFrame();
                return Grab::Unchanged;
            };
            let tex: ID3D11Texture2D = match resource.cast() {
                Ok(t) => t,
                Err(_) => {
                    let _ = self.dupl.ReleaseFrame();
                    return Grab::Unchanged;
                }
            };
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                let _ = self.dupl.ReleaseFrame();
                return Grab::Lost(format!("DXGI format changed to {:?}", desc.Format));
            }
            if self.staging.is_none() || self.staging_w != desc.Width || self.staging_h != desc.Height
            {
                let staging_desc = D3D11_TEXTURE2D_DESC {
                    Width: desc.Width,
                    Height: desc.Height,
                    MipLevels: 1,
                    ArraySize: 1,
                    Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    SampleDesc: DXGI_SAMPLE_DESC {
                        Count: 1,
                        Quality: 0,
                    },
                    Usage: D3D11_USAGE_STAGING,
                    BindFlags: 0,
                    CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                    MiscFlags: 0,
                };
                let mut staging: Option<ID3D11Texture2D> = None;
                if self
                    .device
                    .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                    .is_err()
                {
                    let _ = self.dupl.ReleaseFrame();
                    return Grab::Lost("DXGI staging texture create failed".into());
                }
                self.staging = staging;
                self.staging_w = desc.Width;
                self.staging_h = desc.Height;
            }
            let staging = self.staging.as_ref().unwrap();
            self.context.CopyResource(staging, &tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            if self
                .context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .is_err()
            {
                let _ = self.dupl.ReleaseFrame();
                return Grab::Lost("DXGI Map staging failed".into());
            }
            let w = desc.Width;
            let h = desc.Height;
            let pitch = mapped.RowPitch as usize;
            let src = mapped.pData as *const u8;
            let need = pitch.saturating_mul(h as usize);
            if self.bgra_scratch.len() != need {
                self.bgra_scratch.resize(need, 0);
            }
            std::ptr::copy_nonoverlapping(src, self.bgra_scratch.as_mut_ptr(), need);
            let mut hash = 1469598103934665603u64;
            let step_x = (w / 64).max(1) as usize;
            let step_y = (h / 36).max(1) as usize;
            let mut y = 0usize;
            while y < h as usize {
                let row = src.add(y * pitch);
                let mut x = 0usize;
                while x < w as usize {
                    let p = row.add(x * 4);
                    hash ^= *p as u64;
                    hash = hash.wrapping_mul(1099511628211);
                    hash ^= *p.add(1) as u64;
                    hash = hash.wrapping_mul(1099511628211);
                    hash ^= *p.add(2) as u64;
                    hash = hash.wrapping_mul(1099511628211);
                    x += step_x;
                }
                y += step_y;
            }
            if hash == self.last_hash && self.last_hash != 0 {
                self.context.Unmap(staging, 0);
                let _ = self.dupl.ReleaseFrame();
                return Grab::Unchanged;
            }
            self.last_hash = hash;
            self.bgra = Arc::new(self.bgra_scratch.clone());
            // Keep a coarse frame for letterbox/hash; full RGB convert is too expensive at idle.
            let dw = 480u32.min(w).max(1);
            let dh = ((dw as u64 * h as u64) / w.max(1) as u64).max(1) as u32;
            let mut rgb = vec![0u8; (dw * dh * 3) as usize];
            for y in 0..dh as usize {
                let sy = y * h as usize / dh as usize;
                let row = src.add(sy * pitch);
                for x in 0..dw as usize {
                    let sx = x * w as usize / dw as usize;
                    let p = row.add(sx * 4);
                    let i = (y * dw as usize + x) * 3;
                    rgb[i] = *p.add(2);
                    rgb[i + 1] = *p.add(1);
                    rgb[i + 2] = *p;
                }
            }
            self.context.Unmap(staging, 0);
            let _ = self.dupl.ReleaseFrame();
            let _ = &self.monitor_id;
            Grab::Frame(FrameRgb {
                w: dw,
                h: dh,
                full_w: w,
                full_h: h,
                rgb,
                bgra: self.bgra.clone(),
                pitch: pitch as u32,
            })
        }
    }

    fn output_name(desc: &DXGI_OUTPUT_DESC) -> String {
        String::from_utf16_lossy(
            &desc
                .DeviceName
                .iter()
                .copied()
                .take_while(|c| *c != 0)
                .collect::<Vec<_>>(),
        )
    }

    fn output_matches(desc: &DXGI_OUTPUT_DESC, mon: &MonitorInfo) -> bool {
        let name = output_name(desc);
        if !mon.monitor_stable_id.is_empty() && name.eq_ignore_ascii_case(&mon.monitor_stable_id) {
            return true;
        }
        let r = desc.DesktopCoordinates;
        let cx = mon.logical_x + mon.logical_w / 2;
        let cy = mon.logical_y + mon.logical_h / 2;
        cx >= r.left && cx < r.right && cy >= r.top && cy < r.bottom
    }

    unsafe fn find_output(mon: &MonitorInfo) -> windows::core::Result<(IDXGIAdapter, IDXGIOutput)> {
        let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut adapter_index = 0u32;
        loop {
            let adapter = match factory.EnumAdapters(adapter_index) {
                Ok(a) => a,
                Err(_) => break,
            };
            let mut output_index = 0u32;
            loop {
                match adapter.EnumOutputs(output_index) {
                    Ok(out) => {
                        let desc = out.GetDesc()?;
                        if desc.AttachedToDesktop.as_bool() && output_matches(&desc, mon) {
                            return Ok((adapter, out));
                        }
                        output_index += 1;
                    }
                    Err(_) => break,
                }
            }
            adapter_index += 1;
        }
        Err(windows::core::Error::from_win32())
    }

    unsafe fn open_inner(mon: &MonitorInfo) -> windows::core::Result<DxgiDup> {
        let (adapter, output) = find_output(mon)?;
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        let created = D3D11CreateDevice(
            &adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            None,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        );
        if created.is_err() {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
        }
        let device = device.unwrap();
        let context = context.unwrap();
        let _dxgi_dev: IDXGIDevice = device.cast()?;
        let output1: IDXGIOutput1 = output.cast()?;
        let dupl: IDXGIOutputDuplication = output1.DuplicateOutput(&device)?;
        Ok(DxgiDup {
            device,
            context,
            dupl,
            staging: None,
            staging_w: 0,
            staging_h: 0,
            monitor_id: mon.monitor_stable_id.clone(),
            last_hash: 0,
            bgra_scratch: Vec::new(),
            bgra: Arc::new(Vec::new()),
        })
    }
}

#[cfg(windows)]
#[path = "wgc_impl.rs"]
mod wgc;

fn grab_gdi(mon: &MonitorInfo) -> FrameRgb {
    #[cfg(windows)]
    {
        grab_gdi_win(mon)
    }
    #[cfg(not(windows))]
    {
        let w = mon.logical_w.max(1) as u32;
        let h = mon.logical_h.max(1) as u32;
        FrameRgb {
            w,
            h,
            full_w: w,
            full_h: h,
            rgb: vec![20; (w * h * 3) as usize],
            bgra: Arc::new(Vec::new()),
            pitch: 0,
        }
    }
}

#[cfg(windows)]
fn grab_gdi_win(mon: &MonitorInfo) -> FrameRgb {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };

    let w = mon.logical_w.max(1) as u32;
    let h = mon.logical_h.max(1) as u32;
    unsafe {
        let hdc = GetDC(HWND::default());
        if hdc.is_invalid() {
            return FrameRgb {
                w,
                h,
                full_w: w,
                full_h: h,
                rgb: vec![0; (w * h * 3) as usize],
                bgra: Arc::new(Vec::new()),
                pitch: 0,
            };
        }
        let mem = CreateCompatibleDC(hdc);
        let bmp = CreateCompatibleBitmap(hdc, w as i32, h as i32);
        let old = SelectObject(mem, bmp);
        let _ = BitBlt(
            mem,
            0,
            0,
            w as i32,
            h as i32,
            hdc,
            mon.logical_x,
            mon.logical_y,
            SRCCOPY,
        );
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w * h * 4) as usize];
        let _ = GetDIBits(
            mem,
            bmp,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bmp);
        let _ = DeleteDC(mem);
        ReleaseDC(HWND::default(), hdc);
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        for i in 0..(w * h) as usize {
            rgb[i * 3] = bgra[i * 4 + 2];
            rgb[i * 3 + 1] = bgra[i * 4 + 1];
            rgb[i * 3 + 2] = bgra[i * 4];
        }
        FrameRgb {
            w,
            h,
            full_w: w,
            full_h: h,
            rgb,
            bgra: Arc::new(bgra),
            pitch: w * 4,
        }
    }
}

#[derive(Default)]
pub struct CaptureHub {
    sessions: std::collections::HashMap<String, CaptureSession>,
    paused: bool,
}

impl CaptureHub {
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn grab_if_needed(&mut self, mon: &MonitorInfo, now_ms: u64) -> Option<FrameRgb> {
        if self.paused {
            return self.last_frame(&mon.monitor_stable_id);
        }
        self.sessions
            .entry(mon.monitor_stable_id.clone())
            .or_default()
            .grab_if_needed(mon, now_ms)
    }

    pub fn last_frame(&self, id: &str) -> Option<FrameRgb> {
        self.sessions.get(id).and_then(|s| s.last_frame().cloned())
    }

    pub fn backend(&self) -> &'static str {
        self.sessions
            .values()
            .map(|s| s.backend())
            .find(|b| !b.is_empty())
            .unwrap_or("")
    }

    pub fn last_error(&self) -> String {
        self.sessions
            .values()
            .map(|s| s.last_error().to_string())
            .find(|e| !e.is_empty())
            .unwrap_or_default()
    }

    pub fn retain_ids(&mut self, ids: &[String]) {
        self.sessions.retain(|k, _| ids.iter().any(|id| id == k));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ambilight_core::mapping::LedSample;
    use ambilight_core::scan::LedSampleRect;

    fn bgra_frame(w: u32, h: u32, fill: impl Fn(u32, u32) -> [u8; 3]) -> FrameRgb {
        let pitch = w * 4;
        let mut bgra = vec![0u8; (pitch * h) as usize];
        let mut rgb = vec![0u8; (w * h * 3) as usize];
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = fill(x, y);
                let i = (y * pitch + x * 4) as usize;
                bgra[i] = b;
                bgra[i + 1] = g;
                bgra[i + 2] = r;
                bgra[i + 3] = 255;
                let j = ((y * w + x) * 3) as usize;
                rgb[j] = r;
                rgb[j + 1] = g;
                rgb[j + 2] = b;
            }
        }
        FrameRgb {
            w,
            h,
            full_w: w,
            full_h: h,
            rgb,
            bgra: Arc::new(bgra),
            pitch,
        }
    }

    #[test]
    fn mean_includes_white_stripe_without_median_reject() {
        let frame = bgra_frame(10, 1, |x, _| {
            if x == 0 {
                [255, 255, 255]
            } else {
                [120, 8, 8]
            }
        });
        let lut = SamplingLut {
            leds: vec![LedSample {
                taps: vec![],
                rect: Some(LedSampleRect {
                    monitor_stable_id: "m1".into(),
                    x: 0,
                    y: 0,
                    w: 10,
                    h: 1,
                }),
                fallback_ambient: false,
            }],
        };
        let sampled = sample_lut(&lut, &[("m1".into(), frame)]);
        let avg_r = ((255 + 120 * 9) / 10) as u8;
        let avg_g = ((255 + 8 * 9) / 10) as u8;
        assert_eq!(sampled[0], [avg_r, avg_g, avg_g], "zone sample must be the linear mean");
        assert_ne!(sampled[0], [120, 8, 8], "mean must not ignore the white stripe the way median did");
    }

    #[test]
    fn bgra_to_rgb_and_bounds() {
        let frame = bgra_frame(4, 4, |x, y| {
            if x == 3 && y == 3 {
                [1, 2, 3]
            } else {
                [9, 8, 7]
            }
        });
        let lut = SamplingLut {
            leds: vec![LedSample {
                taps: vec![],
                rect: Some(LedSampleRect {
                    monitor_stable_id: "m1".into(),
                    x: 3,
                    y: 3,
                    w: 8,
                    h: 8,
                }),
                fallback_ambient: false,
            }],
        };
        let sampled = sample_lut(&lut, &[("m1".into(), frame)]);
        assert_eq!(sampled[0], [1, 2, 3]);
    }

    #[test]
    fn even_median_is_upper_central() {
        let mut s = [1u8, 2, 3, 4];
        assert_eq!(median_u8(&mut s), 3);
    }

    #[test]
    fn independent_channel_medians_jump_hue_on_rgb_primaries() {
        let mut rs = [255u8, 0, 0];
        let mut gs = [0u8, 255, 0];
        let mut bs = [0u8, 0, 255];
        let median = [median_u8(&mut rs), median_u8(&mut gs), median_u8(&mut bs)];
        assert_eq!(median, [0, 0, 0], "per-channel median of RGB primaries collapses to black");
        let frame = bgra_frame(3, 1, |x, _| match x {
            0 => [255, 0, 0],
            1 => [0, 255, 0],
            _ => [0, 0, 255],
        });
        let lut = SamplingLut {
            leds: vec![LedSample {
                taps: vec![],
                rect: Some(LedSampleRect {
                    monitor_stable_id: "m1".into(),
                    x: 0,
                    y: 0,
                    w: 3,
                    h: 1,
                }),
                fallback_ambient: false,
            }],
        };
        let sampled = sample_lut(&lut, &[("m1".into(), frame)]);
        assert_eq!(sampled[0], [85, 85, 85], "linear mean keeps a neutral mix instead of a hue jump");
        assert_ne!(sampled[0], median);
    }

    #[test]
    fn mean_rect_sees_magenta_and_yellow_edges() {
        let frame = bgra_frame(32, 18, |x, y| {
            if y < 3 {
                [255, 0, 255]
            } else if y >= 15 {
                [255, 255, 0]
            } else if x < 3 {
                [255, 0, 255]
            } else if x >= 29 {
                [255, 255, 0]
            } else {
                [12, 12, 12]
            }
        });
        let lut = SamplingLut {
            leds: vec![
                LedSample {
                    taps: vec![],
                    rect: Some(LedSampleRect {
                        monitor_stable_id: "m1".into(),
                        x: 0,
                        y: 0,
                        w: 32,
                        h: 3,
                    }),
                    fallback_ambient: false,
                },
                LedSample {
                    taps: vec![],
                    rect: Some(LedSampleRect {
                        monitor_stable_id: "m1".into(),
                        x: 0,
                        y: 15,
                        w: 32,
                        h: 3,
                    }),
                    fallback_ambient: false,
                },
            ],
        };
        let sampled = sample_lut(&lut, &[("m1".into(), frame)]);
        assert_eq!(sampled[0], [255, 0, 255], "top band must be magenta");
        assert_eq!(sampled[1], [255, 255, 0], "bottom band must be yellow");
        assert_ne!(sampled[0], [8, 6, 4]);
        assert_ne!(sampled[1], sampled[0]);
    }

    #[test]
    fn dxgi_backoff_follows_100_250_500_1000() {
        assert_eq!(next_dxgi_backoff_ms(0), 250);
        assert_eq!(next_dxgi_backoff_ms(100), 250);
        assert_eq!(next_dxgi_backoff_ms(250), 500);
        assert_eq!(next_dxgi_backoff_ms(500), 1000);
        assert_eq!(next_dxgi_backoff_ms(1000), 1000);
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::FrameRgb;
    use ambilight_core::mapping::MonitorInfo;
    use core_graphics::display::CGDisplay;
    use std::sync::Arc;

    pub fn grab(mon: &MonitorInfo) -> FrameRgb {
        let id = mon
            .monitor_stable_id
            .parse::<u32>()
            .unwrap_or_else(|_| CGDisplay::main().id);
        let display = CGDisplay::new(id);
        let w = mon.logical_w.max(1) as u32;
        let h = mon.logical_h.max(1) as u32;
        let Some(image) = display.image() else {
            return FrameRgb {
                w,
                h,
                full_w: w,
                full_h: h,
                rgb: vec![0; (w * h * 3) as usize],
                bgra: Arc::new(Vec::new()),
                pitch: 0,
            };
        };
        let iw = image.width() as u32;
        let ih = image.height() as u32;
        let data = image.data();
        let bytes = data.bytes();
        let bpp = (image.bits_per_pixel() / 8).max(1) as usize;
        let stride = image.bytes_per_row() as usize;
        let mut bgra = vec![0u8; (iw * ih * 4) as usize];
        let mut rgb = vec![0u8; (iw * ih * 3) as usize];
        for y in 0..ih as usize {
            for x in 0..iw as usize {
                let src = y * stride + x * bpp;
                if src + 2 >= bytes.len() {
                    continue;
                }
                let b = bytes[src];
                let g = bytes[src + 1];
                let r = bytes[src + 2];
                let di = (y * iw as usize + x) * 4;
                bgra[di] = b;
                bgra[di + 1] = g;
                bgra[di + 2] = r;
                bgra[di + 3] = 255;
                let ri = (y * iw as usize + x) * 3;
                rgb[ri] = r;
                rgb[ri + 1] = g;
                rgb[ri + 2] = b;
            }
        }
        FrameRgb {
            w: iw,
            h: ih,
            full_w: iw,
            full_h: ih,
            rgb,
            bgra: Arc::new(bgra),
            pitch: iw * 4,
        }
    }
}
