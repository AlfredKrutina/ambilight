//! Native click-through live overlay. One persistent layered HWND per monitor.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use ambilight_core::overlay_geom::{overlay_edges, OverlayMonitorGeom};
use ambilight_core::scan::ScanMargins;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OverlayMonitorState {
    pub id: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpi_scale: f32,
    pub margins: ScanMargins,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct OverlayRequest {
    pub on: bool,
    #[serde(default)]
    pub highlight: String,
    #[serde(default)]
    pub led_dots: bool,
    #[serde(default)]
    pub monitors: Vec<OverlayMonitorState>,
}

#[derive(Clone, Debug, Serialize)]
pub struct OverlayStatus {
    pub on: bool,
    pub affinity_ok: bool,
    pub hwnds: usize,
    pub warning: Option<String>,
}

static ON: AtomicBool = AtomicBool::new(false);
static AFFINITY_OK: AtomicBool = AtomicBool::new(true);
static HWND_COUNT: Mutex<usize> = Mutex::new(0);
static WARNING: Mutex<Option<String>> = Mutex::new(None);

pub fn overlay_status() -> OverlayStatus {
    OverlayStatus {
        on: ON.load(Ordering::SeqCst),
        affinity_ok: AFFINITY_OK.load(Ordering::SeqCst),
        hwnds: *HWND_COUNT.lock().unwrap_or_else(|e| e.into_inner()),
        warning: WARNING.lock().unwrap_or_else(|e| e.into_inner()).clone(),
    }
}

#[cfg(not(windows))]
pub fn start_overlay_thread() {}

#[cfg(not(windows))]
pub fn apply_overlay(_req: OverlayRequest) -> OverlayStatus {
    overlay_status()
}

#[cfg(not(windows))]
pub fn toggle_overlay() -> OverlayStatus {
    overlay_status()
}

#[cfg(not(windows))]
pub fn shutdown_overlay() {}

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::sync::atomic::AtomicU64;
    use std::thread;
    use std::time::{Duration, Instant};

    use ambilight_core::scan::Edge;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
    use windows::Win32::Graphics::Gdi::{
        BeginPaint, CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, EndPaint, GetDC,
        ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
        HDC, HGDIOBJ, PAINTSTRUCT,
    };
    use windows::Win32::UI::HiDpi::{
        SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, KillTimer,
        PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowDisplayAffinity,
        SetWindowPos, TranslateMessage, UpdateLayeredWindow, HMENU, HTTRANSPARENT, HWND_TOPMOST,
        MA_NOACTIVATE, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
        ULW_ALPHA,
        WDA_EXCLUDEFROMCAPTURE, WM_APP, WM_DESTROY, WM_DISPLAYCHANGE, WM_ERASEBKGND, WM_HOTKEY,
        WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_LAYERED,
        WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
    };

    const CLASS: &[u16] = &[
        b'A' as u16, b'm' as u16, b'b' as u16, b'i' as u16, b'O' as u16, b'v' as u16, b'l' as u16,
        0,
    ];
    const WM_OVERLAY_APPLY: u32 = WM_APP + 21;
    const WM_OVERLAY_QUIT: u32 = WM_APP + 22;
    const WM_OVERLAY_TOGGLE: u32 = WM_APP + 23;
    const HOTKEY_ID: i32 = 0xA10;
    const TIMER_REDRAW: usize = 1;
    const REDRAW_MIN: Duration = Duration::from_millis(16);

    struct Surface {
        hdc: isize,
        hbmp: isize,
        old: isize,
        bits: isize,
        w: i32,
        h: i32,
        dpi_scale: f32,
    }

    struct OverlayWin {
        hwnd: isize,
        id: String,
        state: OverlayMonitorState,
        surface: Surface,
    }

    static HOST: Mutex<isize> = Mutex::new(0);
    static WINS: Mutex<Vec<OverlayWin>> = Mutex::new(Vec::new());
    static PENDING: Mutex<Option<OverlayRequest>> = Mutex::new(None);
    static LAST: Mutex<OverlayRequest> = Mutex::new(OverlayRequest {
        on: false,
        highlight: String::new(),
        led_dots: false,
        monitors: Vec::new(),
    });
    static STARTED: AtomicBool = AtomicBool::new(false);
    static REQ_GEN: AtomicU64 = AtomicU64::new(0);
    static DONE_GEN: AtomicU64 = AtomicU64::new(0);
    static DIRTY: AtomicBool = AtomicBool::new(false);
    static LAST_PAINT: Mutex<Option<Instant>> = Mutex::new(None);
    static HIGHLIGHT: Mutex<String> = Mutex::new(String::new());

    fn lock_host() -> isize {
        *HOST.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn hwnd_from(raw: isize) -> HWND {
        HWND(raw as *mut c_void)
    }

    pub fn start_overlay_thread() {
        if STARTED.swap(true, Ordering::SeqCst) {
            return;
        }
        thread::Builder::new()
            .name("al-overlay".into())
            .spawn(|| unsafe { thread_main() })
            .ok();
    }

    fn wait_host() {
        let start = Instant::now();
        while lock_host() == 0 && start.elapsed() < Duration::from_millis(500) {
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn wait_done(gen: u64) {
        let start = Instant::now();
        while DONE_GEN.load(Ordering::SeqCst) < gen && start.elapsed() < Duration::from_millis(250)
        {
            thread::sleep(Duration::from_millis(1));
        }
    }

    fn post_host(msg: u32) {
        let host = lock_host();
        if host != 0 {
            unsafe {
                let _ = PostMessageW(hwnd_from(host), msg, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn apply_overlay(req: OverlayRequest) -> OverlayStatus {
        // Overlay windows exist only after an explicit on=true request.
        if !req.on && !STARTED.load(Ordering::SeqCst) {
            ON.store(false, Ordering::SeqCst);
            return overlay_status();
        }
        start_overlay_thread();
        wait_host();
        let gen = REQ_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        *PENDING.lock().unwrap_or_else(|e| e.into_inner()) = Some(req);
        post_host(WM_OVERLAY_APPLY);
        wait_done(gen);
        overlay_status()
    }

    /// Toggle used by tray/hotkey owners. Safe to call from any thread.
    pub fn toggle_overlay() -> OverlayStatus {
        start_overlay_thread();
        wait_host();
        post_host(WM_OVERLAY_TOGGLE);
        let start = Instant::now();
        let was_on = ON.load(Ordering::SeqCst);
        while ON.load(Ordering::SeqCst) == was_on && start.elapsed() < Duration::from_millis(250) {
            thread::sleep(Duration::from_millis(1));
        }
        overlay_status()
    }

    pub fn shutdown_overlay() {
        if !STARTED.load(Ordering::SeqCst) {
            destroy_all();
            return;
        }
        post_host(WM_OVERLAY_QUIT);
        let start = Instant::now();
        while (ON.load(Ordering::SeqCst) || lock_host() != 0)
            && start.elapsed() < Duration::from_millis(500)
        {
            thread::sleep(Duration::from_millis(1));
        }
        ON.store(false, Ordering::SeqCst);
        *HWND_COUNT.lock().unwrap_or_else(|e| e.into_inner()) = 0;
    }

    unsafe fn thread_main() {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            lpszClassName: PCWSTR(CLASS.as_ptr()),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let host = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(CLASS.as_ptr()),
            PCWSTR(CLASS.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            HMENU::default(),
            None,
            None,
        )
        .unwrap_or(HWND(std::ptr::null_mut()));
        *HOST.lock().unwrap_or_else(|e| e.into_inner()) = host.0 as isize;
        let _ = RegisterHotKey(host, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x4F);

        if PENDING.lock().unwrap_or_else(|e| e.into_inner()).is_some() {
            let _ = PostMessageW(host, WM_OVERLAY_APPLY, WPARAM(0), LPARAM(0));
        }

        loop {
            let mut msg = MSG::default();
            let gm = GetMessageW(&mut msg, None, 0, 0);
            if !gm.as_bool() {
                break;
            }
            if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                toggle_now();
                continue;
            }
            if msg.message == WM_OVERLAY_TOGGLE {
                toggle_now();
                continue;
            }
            if msg.message == WM_OVERLAY_APPLY {
                drain_pending();
                continue;
            }
            if msg.message == WM_OVERLAY_QUIT {
                let _ = KillTimer(host, TIMER_REDRAW);
                destroy_all();
                let _ = UnregisterHotKey(host, HOTKEY_ID);
                PostQuitMessage(0);
                continue;
            }
            if msg.message == WM_TIMER && msg.wParam.0 == TIMER_REDRAW {
                let _ = KillTimer(host, TIMER_REDRAW);
                if DIRTY.swap(false, Ordering::SeqCst) {
                    paint_all();
                }
                continue;
            }
            if msg.message == WM_DISPLAYCHANGE {
                on_display_change();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        destroy_all();
        if host.0 != std::ptr::null_mut() {
            let _ = DestroyWindow(host);
        }
        *HOST.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        STARTED.store(false, Ordering::SeqCst);
    }

    unsafe fn drain_pending() {
        let req = PENDING.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(req) = req {
            apply_now(req);
        }
        DONE_GEN.store(REQ_GEN.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    unsafe fn toggle_now() {
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
        last.on = !last.on;
        if last.on {
            last.monitors = live_monitors(&last);
        }
        apply_now(last);
    }

    fn live_monitors(prev: &OverlayRequest) -> Vec<OverlayMonitorState> {
        crate::monitors::list_monitors()
            .into_iter()
            .map(|m| {
                let margins = prev
                    .monitors
                    .iter()
                    .find(|p| p.id == m.monitor_stable_id)
                    .map(|p| p.margins)
                    .unwrap_or_default();
                OverlayMonitorState {
                    id: m.monitor_stable_id,
                    x: m.logical_x,
                    y: m.logical_y,
                    w: m.logical_w,
                    h: m.logical_h,
                    dpi_scale: m.dpi_scale,
                    margins,
                }
            })
            .collect()
    }

    fn sync_physical(req: &mut OverlayRequest) {
        if !req.on {
            return;
        }
        let live = crate::monitors::list_monitors();
        if req.monitors.is_empty() {
            req.monitors = live_monitors(req);
            return;
        }
        for mon in &mut req.monitors {
            if let Some(m) = live.iter().find(|x| x.monitor_stable_id == mon.id) {
                mon.x = m.logical_x;
                mon.y = m.logical_y;
                mon.w = m.logical_w;
                mon.h = m.logical_h;
                mon.dpi_scale = m.dpi_scale;
            }
        }
        req.monitors.retain(|m| m.w > 0 && m.h > 0);
    }

    unsafe fn apply_now(mut req: OverlayRequest) {
        sync_physical(&mut req);
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = req.clone();
        *HIGHLIGHT.lock().unwrap_or_else(|e| e.into_inner()) = req.highlight.clone();
        if !req.on {
            destroy_all();
            return;
        }

        let mut affinity_ok = true;
        let mut warning = None;
        {
            let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
            wins.retain(|w| {
                let keep = req.monitors.iter().any(|m| m.id == w.id);
                if !keep {
                    free_win(w);
                }
                keep
            });

            for mon in &req.monitors {
                if let Some(existing) = wins.iter_mut().find(|w| w.id == mon.id) {
                    update_existing(existing, mon);
                    continue;
                }
                if let Some(created) = create_win(mon, &mut affinity_ok, &mut warning) {
                    wins.push(created);
                }
            }
            *HWND_COUNT.lock().unwrap_or_else(|e| e.into_inner()) = wins.len();
        }

        AFFINITY_OK.store(affinity_ok, Ordering::SeqCst);
        *WARNING.lock().unwrap_or_else(|e| e.into_inner()) = warning;
        if !affinity_ok {
            destroy_all();
            ON.store(false, Ordering::SeqCst);
            tracing::error!("overlay disabled because capture exclusion failed");
            return;
        }
        ON.store(true, Ordering::SeqCst);
        request_paint();
    }

    unsafe fn update_existing(win: &mut OverlayWin, mon: &OverlayMonitorState) {
        let moved = win.state.x != mon.x
            || win.state.y != mon.y
            || win.state.w != mon.w
            || win.state.h != mon.h;
        let resized = win.state.w != mon.w
            || win.state.h != mon.h
            || (win.state.dpi_scale - mon.dpi_scale).abs() > f32::EPSILON
            || win.surface.w != mon.w
            || win.surface.h != mon.h;
        win.state = mon.clone();
        if moved {
            let _ = SetWindowPos(
                hwnd_from(win.hwnd),
                HWND::default(),
                mon.x,
                mon.y,
                mon.w,
                mon.h,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
        }
        if resized {
            free_surface(&mut win.surface);
            if let Some(surface) = create_surface(mon.w, mon.h, mon.dpi_scale) {
                win.surface = surface;
            }
        }
    }

    unsafe fn create_win(
        mon: &OverlayMonitorState,
        affinity_ok: &mut bool,
        warning: &mut Option<String>,
    ) -> Option<OverlayWin> {
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED
                | WS_EX_TRANSPARENT
                | WS_EX_TOPMOST
                | WS_EX_TOOLWINDOW
                | WS_EX_NOACTIVATE,
            PCWSTR(CLASS.as_ptr()),
            PCWSTR(CLASS.as_ptr()),
            WS_POPUP,
            mon.x,
            mon.y,
            mon.w,
            mon.h,
            None,
            HMENU::default(),
            None,
            None,
        )
        .ok()?;
        if SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE).is_err() {
            *affinity_ok = false;
            *warning = Some(
                "SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE) failed; overlay may be captured."
                    .into(),
            );
            tracing::error!("SetWindowDisplayAffinity failed for overlay {}", mon.id);
        }
        let _ = SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            mon.x,
            mon.y,
            mon.w,
            mon.h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        let Some(surface) = create_surface(mon.w, mon.h, mon.dpi_scale) else {
            let _ = DestroyWindow(hwnd);
            return None;
        };
        Some(OverlayWin {
            hwnd: hwnd.0 as isize,
            id: mon.id.clone(),
            state: mon.clone(),
            surface,
        })
    }

    unsafe fn create_surface(w: i32, h: i32, dpi_scale: f32) -> Option<Surface> {
        let w = w.max(1);
        let h = h.max(1);
        let hdc_screen = GetDC(None);
        let hdc = CreateCompatibleDC(hdc_screen);
        ReleaseDC(None, hdc_screen);
        if hdc.is_invalid() {
            return None;
        }
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let hbmp = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            .unwrap_or(HBITMAP::default());
        if hbmp.is_invalid() || bits.is_null() {
            let _ = DeleteDC(hdc);
            return None;
        }
        let old = SelectObject(hdc, HGDIOBJ(hbmp.0));
        Some(Surface {
            hdc: hdc.0 as isize,
            hbmp: hbmp.0 as isize,
            old: old.0 as isize,
            bits: bits as isize,
            w,
            h,
            dpi_scale,
        })
    }

    unsafe fn free_surface(surface: &mut Surface) {
        if surface.hdc != 0 {
            let hdc = HDC(surface.hdc as *mut c_void);
            if surface.old != 0 {
                SelectObject(hdc, HGDIOBJ(surface.old as *mut c_void));
            }
            if surface.hbmp != 0 {
                let _ = DeleteObject(HGDIOBJ(surface.hbmp as *mut c_void));
            }
            let _ = DeleteDC(hdc);
        }
        surface.hdc = 0;
        surface.hbmp = 0;
        surface.old = 0;
        surface.bits = 0;
    }

    unsafe fn free_win(win: &OverlayWin) {
        let mut surface = Surface {
            hdc: win.surface.hdc,
            hbmp: win.surface.hbmp,
            old: win.surface.old,
            bits: win.surface.bits,
            w: win.surface.w,
            h: win.surface.h,
            dpi_scale: win.surface.dpi_scale,
        };
        free_surface(&mut surface);
        if win.hwnd != 0 {
            let _ = DestroyWindow(hwnd_from(win.hwnd));
        }
    }

    fn destroy_all() {
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        for w in wins.drain(..) {
            unsafe {
                free_win(&w);
            }
        }
        *HWND_COUNT.lock().unwrap_or_else(|e| e.into_inner()) = 0;
        ON.store(false, Ordering::SeqCst);
        DIRTY.store(false, Ordering::SeqCst);
    }

    unsafe fn on_display_change() {
        if !ON.load(Ordering::SeqCst) {
            return;
        }
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner()).clone();
        last.monitors = live_monitors(&last);
        apply_now(last);
        let wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        for w in wins.iter() {
            let _ = SetWindowPos(
                hwnd_from(w.hwnd),
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            );
        }
    }

    fn request_paint() {
        DIRTY.store(true, Ordering::SeqCst);
        let now = Instant::now();
        let last = LAST_PAINT.lock().unwrap_or_else(|e| e.into_inner());
        let due = last
            .map(|t| now.duration_since(t) >= REDRAW_MIN)
            .unwrap_or(true);
        if due {
            drop(last);
            unsafe {
                paint_all();
            }
            DIRTY.store(false, Ordering::SeqCst);
        } else {
            let host = lock_host();
            if host != 0 {
                unsafe {
                    let _ = SetTimer(hwnd_from(host), TIMER_REDRAW, 16, None);
                }
            }
        }
    }

    unsafe fn paint_all() {
        let highlight = HIGHLIGHT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut wins = WINS.lock().unwrap_or_else(|e| e.into_inner());
        for win in wins.iter_mut() {
            paint_win(win, &highlight);
        }
        *LAST_PAINT.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    unsafe fn paint_win(win: &mut OverlayWin, highlight: &str) {
        if win.surface.bits == 0 || win.surface.hdc == 0 {
            return;
        }
        let w = win.surface.w.max(1);
        let h = win.surface.h.max(1);
        let px = std::slice::from_raw_parts_mut(win.surface.bits as *mut u32, (w * h) as usize);
        px.fill(0);
        let edges = overlay_edges(
            OverlayMonitorGeom {
                x: win.state.x,
                y: win.state.y,
                w: win.state.w,
                h: win.state.h,
            },
            win.state.margins,
            win.state.dpi_scale,
        );
        draw_side(px, w, h, &win.state, &edges, Edge::Top, highlight);
        draw_side(px, w, h, &win.state, &edges, Edge::Bottom, highlight);
        draw_side(px, w, h, &win.state, &edges, Edge::Left, highlight);
        draw_side(px, w, h, &win.state, &edges, Edge::Right, highlight);

        let blend = windows::Win32::Graphics::Gdi::BLENDFUNCTION {
            BlendOp: 0,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: 1,
        };
        let src = POINT { x: 0, y: 0 };
        let dst = POINT {
            x: win.state.x,
            y: win.state.y,
        };
        let size = SIZE { cx: w, cy: h };
        let hdc_screen = GetDC(None);
        let _ = UpdateLayeredWindow(
            hwnd_from(win.hwnd),
            hdc_screen,
            Some(&dst),
            Some(&size),
            HDC(win.surface.hdc as *mut c_void),
            Some(&src),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        ReleaseDC(None, hdc_screen);
    }

    fn premul(r: u8, g: u8, b: u8, a: u8) -> u32 {
        let aa = a as u32;
        let rr = (r as u32 * aa) / 255;
        let gg = (g as u32 * aa) / 255;
        let bb = (b as u32 * aa) / 255;
        (aa << 24) | (rr << 16) | (gg << 8) | bb
    }

    fn put(px: &mut [u32], w: i32, h: i32, x: i32, y: i32, c: u32) {
        if x < 0 || y < 0 || x >= w || y >= h {
            return;
        }
        px[(y * w + x) as usize] = c;
    }

    fn clamp_local_x(mon: &OverlayMonitorState, abs_x: i32) -> i32 {
        let max_x = mon.x + mon.w.max(1) - 1;
        abs_x.clamp(mon.x, max_x) - mon.x
    }

    fn clamp_local_y(mon: &OverlayMonitorState, abs_y: i32) -> i32 {
        let max_y = mon.y + mon.h.max(1) - 1;
        abs_y.clamp(mon.y, max_y) - mon.y
    }

    fn draw_side(
        px: &mut [u32],
        w: i32,
        h: i32,
        mon: &OverlayMonitorState,
        edges: &ambilight_core::overlay_geom::OverlayEdges,
        side: Edge,
        highlight: &str,
    ) {
        let active = highlight.is_empty()
            || highlight == "all"
            || highlight
                == match side {
                    Edge::Top => "top",
                    Edge::Right => "right",
                    Edge::Bottom => "bottom",
                    Edge::Left => "left",
                };
        if !highlight.is_empty() && highlight != "all" && !active {
            return;
        }
        let outer_a = if active { 230 } else { 110 };
        let inner_a = if active { 200 } else { 90 };
        let outer_c = premul(255, 196, 120, outer_a);
        let inner_c = premul(120, 210, 255, inner_a);
        match side {
            Edge::Top => {
                let oy = clamp_local_y(mon, edges.top.outer);
                let iy = clamp_local_y(mon, edges.top.inner);
                for x in 0..w {
                    put(px, w, h, x, oy, outer_c);
                    put(px, w, h, x, iy, inner_c);
                }
            }
            Edge::Bottom => {
                let oy = clamp_local_y(mon, edges.bottom.outer);
                let iy = clamp_local_y(mon, edges.bottom.inner);
                for x in 0..w {
                    put(px, w, h, x, oy, outer_c);
                    put(px, w, h, x, iy, inner_c);
                }
            }
            Edge::Left => {
                let ox = clamp_local_x(mon, edges.left.outer);
                let ix = clamp_local_x(mon, edges.left.inner);
                for y in 0..h {
                    put(px, w, h, ox, y, outer_c);
                    put(px, w, h, ix, y, inner_c);
                }
            }
            Edge::Right => {
                let ox = clamp_local_x(mon, edges.right.outer);
                let ix = clamp_local_x(mon, edges.right.inner);
                for y in 0..h {
                    put(px, w, h, ox, y, outer_c);
                    put(px, w, h, ix, y, inner_c);
                }
            }
        }
    }

    unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
            WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
            WM_ERASEBKGND => LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let _ = BeginPaint(hwnd, &mut ps);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_DESTROY => LRESULT(0),
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(windows)]
pub use win::{apply_overlay, shutdown_overlay, start_overlay_thread, toggle_overlay};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_off_reports_zero_hwnds() {
        shutdown_overlay();
        let st = overlay_status();
        assert!(!st.on);
        assert_eq!(st.hwnds, 0);
    }
}
