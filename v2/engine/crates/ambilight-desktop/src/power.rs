use std::sync::atomic::{AtomicBool, Ordering};

static DISPLAY_OFF: AtomicBool = AtomicBool::new(false);
static SLEEPING: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);

pub fn display_off() -> bool {
    #[cfg(target_os = "macos")]
    {
        return crate::mac::display_off() || DISPLAY_OFF.load(Ordering::SeqCst);
    }
    #[cfg(not(target_os = "macos"))]
    DISPLAY_OFF.load(Ordering::SeqCst)
}

pub fn sleeping() -> bool {
    #[cfg(target_os = "macos")]
    {
        return crate::mac::sleeping() || SLEEPING.load(Ordering::SeqCst);
    }
    #[cfg(not(target_os = "macos"))]
    SLEEPING.load(Ordering::SeqCst)
}

pub fn session_locked() -> bool {
    session_locked_impl()
}

pub fn start_watch() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    start_watch_impl();
}

#[cfg(windows)]
fn session_locked_impl() -> bool {
    use windows::Win32::System::RemoteDesktop::{
        WTSQuerySessionInformationW, WTSFreeMemory, WTS_CURRENT_SERVER_HANDLE, WTS_CURRENT_SESSION,
        WTSSessionInfoEx,
    };
    unsafe {
        let mut buf = windows::core::PWSTR::null();
        let mut bytes = 0u32;
        if WTSQuerySessionInformationW(
            WTS_CURRENT_SERVER_HANDLE,
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buf,
            &mut bytes,
        )
        .is_err()
            || buf.is_null()
        {
            return false;
        }
        // WTSINFOEXW: Level @0, SessionFlags @16 on Win64. 0=locked, 1=unlocked.
        let level = *(buf.0 as *const i32);
        let flags = *((buf.0 as *const u8).add(16) as *const i32);
        WTSFreeMemory(buf.0 as *mut _);
        level == 1 && flags == 0
    }
}

#[cfg(target_os = "macos")]
fn session_locked_impl() -> bool {
    crate::mac::session_locked()
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn session_locked_impl() -> bool {
    false
}

#[cfg(windows)]
fn start_watch_impl() {
    std::thread::Builder::new()
        .name("al-power-watch".into())
        .spawn(|| unsafe { watch_loop() })
        .ok();
}

#[cfg(target_os = "macos")]
fn start_watch_impl() {
    crate::mac::start_watch();
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn start_watch_impl() {}

#[cfg(windows)]
unsafe fn watch_loop() {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Power::{
        RegisterPowerSettingNotification, HPOWERNOTIFY,
    };
    use windows::Win32::System::RemoteDesktop::WTSRegisterSessionNotification;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, RegisterClassW,
        TranslateMessage, DEVICE_NOTIFY_WINDOW_HANDLE, HWND_MESSAGE, MSG, WINDOW_EX_STYLE,
        WINDOW_STYLE, WM_POWERBROADCAST, WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_SESSION_LOCK,
        WTS_SESSION_UNLOCK, PBT_APMRESUMEAUTOMATIC, PBT_APMSUSPEND, PBT_POWERSETTINGCHANGE,
    };

    const GUID_CONSOLE_DISPLAY_STATE: windows::core::GUID = windows::core::GUID::from_u128(
        0x6FE69556_704A_47A0_8F24_C28D936FDA47,
    );

    unsafe extern "system" fn wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_WTSSESSION_CHANGE => {
                if wparam.0 as u32 == WTS_SESSION_LOCK {
                    // lock is polled via WTS as well
                } else if wparam.0 as u32 == WTS_SESSION_UNLOCK {
                }
                LRESULT(0)
            }
            WM_POWERBROADCAST => {
                let ev = wparam.0 as u32;
                if ev == PBT_APMSUSPEND {
                    SLEEPING.store(true, Ordering::SeqCst);
                } else if ev == PBT_APMRESUMEAUTOMATIC {
                    SLEEPING.store(false, Ordering::SeqCst);
                } else if ev == PBT_POWERSETTINGCHANGE && lparam.0 != 0 {
                    #[repr(C)]
                    struct PowerbroadcastSetting {
                        power_setting: windows::core::GUID,
                        data_length: u32,
                        data: [u8; 1],
                    }
                    let p = &*(lparam.0 as *const PowerbroadcastSetting);
                    if p.power_setting == GUID_CONSOLE_DISPLAY_STATE {
                        DISPLAY_OFF.store(p.data[0] == 0, Ordering::SeqCst);
                    }
                }
                LRESULT(1)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    let class = WNDCLASSW {
        lpfnWndProc: Some(wndproc),
        lpszClassName: w!("AmbiLightV2PowerWatch"),
        ..Default::default()
    };
    let _ = RegisterClassW(&class);
    let hwnd = CreateWindowExW(
        WINDOW_EX_STYLE::default(),
        w!("AmbiLightV2PowerWatch"),
        w!("al-power"),
        WINDOW_STYLE::default(),
        0,
        0,
        0,
        0,
        HWND_MESSAGE,
        None,
        None,
        None,
    );
    let Ok(hwnd) = hwnd else {
        return;
    };
    let _ = WTSRegisterSessionNotification(hwnd, 0);
    let _: Result<HPOWERNOTIFY, _> = RegisterPowerSettingNotification(
        hwnd,
        &GUID_CONSOLE_DISPLAY_STATE,
        DEVICE_NOTIFY_WINDOW_HANDLE,
    );
    let mut msg = MSG::default();
    while GetMessageW(&mut msg, HWND::default(), 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
}
