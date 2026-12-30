use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use ambilight_core::detector::DetectorInput;

use crate::power;

struct Cache {
    at_ms: u64,
    smtc_playing: bool,
    smtc_video: bool,
    fullscreen: bool,
    d3d: bool,
    peak: f32,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache {
    at_ms: 0,
    smtc_playing: false,
    smtc_video: false,
    fullscreen: false,
    d3d: false,
    peak: 0.0,
});

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn sample_activity(now_ms_in: u64) -> DetectorInput {
    power::start_watch();
    let t = if now_ms_in == 0 { now_ms() } else { now_ms_in };
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if t.saturating_sub(cache.at_ms) >= 500 {
        let (smtc_playing, smtc_video) = smtc_state();
        cache.smtc_playing = smtc_playing;
        cache.smtc_video = smtc_video;
        cache.fullscreen = foreground_fullscreen();
        cache.d3d = notification_busy();
        cache.peak = wasapi_peak();
        cache.at_ms = t;
    }
    DetectorInput {
        fullscreen: cache.fullscreen,
        d3d_exclusive: cache.d3d,
        smtc_playing: cache.smtc_playing,
        smtc_video: cache.smtc_video,
        wasapi_peak: cache.peak,
        locked_or_sleep: power::session_locked() || power::sleeping(),
        display_off: power::display_off(),
        source_screen: false,
        allow_auto_music: false,
        now_ms: t,
    }
}

#[cfg(windows)]
fn notification_busy() -> bool {
    use windows::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_BUSY, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    unsafe {
        match SHQueryUserNotificationState() {
            Ok(s) => s == QUNS_BUSY || s == QUNS_RUNNING_D3D_FULL_SCREEN,
            Err(_) => false,
        }
    }
}

#[cfg(windows)]
fn foreground_fullscreen() -> bool {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowRect};
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return false;
        }
        let mut wr = RECT::default();
        if GetWindowRect(hwnd, &mut wr).is_err() {
            return false;
        }
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return false;
        }
        wr.left <= mi.rcMonitor.left
            && wr.top <= mi.rcMonitor.top
            && wr.right >= mi.rcMonitor.right
            && wr.bottom >= mi.rcMonitor.bottom
    }
}

#[cfg(windows)]
fn smtc_state() -> (bool, bool) {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    };
    let Ok(op) = GlobalSystemMediaTransportControlsSessionManager::RequestAsync() else {
        return (false, false);
    };
    let Ok(mgr) = op.get() else {
        return (false, false);
    };
    let Ok(session) = mgr.GetCurrentSession() else {
        return (false, false);
    };
    let playing = session
        .GetPlaybackInfo()
        .ok()
        .and_then(|i| i.PlaybackStatus().ok())
        .map(|s| s == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
        .unwrap_or(false);
    let video = session
        .TryGetMediaPropertiesAsync()
        .ok()
        .and_then(|op| op.get().ok())
        .and_then(|p| p.PlaybackType().ok())
        .and_then(|t| t.Value().ok())
        .map(|v| v == windows::Media::MediaPlaybackType::Video)
        .unwrap_or(false);
    (playing, video)
}

#[cfg(windows)]
fn wasapi_peak() -> f32 {
    use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
    };
    unsafe {
        static COM: std::sync::Once = std::sync::Once::new();
        COM.call_once(|| {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        });
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return 0.0;
        };
        let Ok(device) = enumerator.GetDefaultAudioEndpoint(eRender, eConsole) else {
            return 0.0;
        };
        let Ok(meter) = device.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) else {
            return 0.0;
        };
        meter.GetPeakValue().unwrap_or(0.0)
    }
}

#[cfg(target_os = "macos")]
fn notification_busy() -> bool {
    crate::mac::foreground_fullscreen()
}
#[cfg(target_os = "macos")]
fn foreground_fullscreen() -> bool {
    crate::mac::foreground_fullscreen()
}
#[cfg(target_os = "macos")]
fn smtc_state() -> (bool, bool) {
    crate::mac::now_playing()
}
#[cfg(target_os = "macos")]
fn wasapi_peak() -> f32 {
    crate::mac::audio_peak()
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn notification_busy() -> bool {
    false
}
#[cfg(all(not(windows), not(target_os = "macos")))]
fn foreground_fullscreen() -> bool {
    false
}
#[cfg(all(not(windows), not(target_os = "macos")))]
fn smtc_state() -> (bool, bool) {
    (false, false)
}
#[cfg(all(not(windows), not(target_os = "macos")))]
fn wasapi_peak() -> f32 {
    0.0
}
