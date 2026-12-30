use ambilight_core::mapping::{MonitorInfo, Rotation};

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
    use windows::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW, DEVMODEW, ENUM_CURRENT_SETTINGS,
        HDC, HMONITOR, MONITORINFOEXW,
    };
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

    struct Acc(Vec<MonitorInfo>);

    unsafe extern "system" fn cb(
        hmon: HMONITOR,
        _hdc: HDC,
        _rc: *mut RECT,
        data: LPARAM,
    ) -> BOOL {
        let acc = &mut *(data.0 as *mut Acc);
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(hmon, &mut info.monitorInfo).as_bool() {
            let rc = info.monitorInfo.rcMonitor;
            let name = String::from_utf16_lossy(
                &info
                    .szDevice
                    .iter()
                    .copied()
                    .take_while(|c| *c != 0)
                    .collect::<Vec<_>>(),
            );
            let w = rc.right - rc.left;
            let h = rc.bottom - rc.top;
            let mut dpi_x = 96u32;
            let mut dpi_y = 96u32;
            let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
            let dpi_scale = (dpi_x.max(dpi_y) as f32 / 96.0).max(0.5);
            let mut rotation = Rotation::Deg0;
            let mut dm = DEVMODEW::default();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            let device = windows::core::PCWSTR(info.szDevice.as_ptr());
            if EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut dm).as_bool() {
                rotation = Rotation::from_degrees(match dm.Anonymous1.Anonymous2.dmDisplayOrientation.0 {
                    1 => 90,
                    2 => 180,
                    3 => 270,
                    _ => 0,
                });
            }
            acc.0.push(MonitorInfo {
                monitor_stable_id: name,
                logical_x: rc.left,
                logical_y: rc.top,
                logical_w: w,
                logical_h: h,
                physical_w_mm: w as f32 * 0.25,
                physical_h_mm: h as f32 * 0.25,
                dpi_scale,
                rotation,
                connected: true,
            });
        }
        TRUE
    }

    pub fn list_monitors() -> Vec<MonitorInfo> {
        let mut acc = Acc(Vec::new());
        unsafe {
            let _ = EnumDisplayMonitors(
                HDC::default(),
                None,
                Some(cb),
                LPARAM(&mut acc as *mut Acc as isize),
            );
        }
        acc.0
    }
}

#[cfg(windows)]
pub fn list_monitors() -> Vec<MonitorInfo> {
    win::list_monitors()
}

#[cfg(target_os = "macos")]
pub fn list_monitors() -> Vec<MonitorInfo> {
    mac::list_monitors()
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use core_graphics::display::CGDisplay;

    pub fn list_monitors() -> Vec<MonitorInfo> {
        let Ok(ids) = CGDisplay::active_displays() else {
            return Vec::new();
        };
        ids.into_iter()
            .map(|id| {
                let d = CGDisplay::new(id);
                let b = d.bounds();
                let w = b.size.width.round() as i32;
                let h = b.size.height.round() as i32;
                MonitorInfo {
                    monitor_stable_id: id.to_string(),
                    logical_x: b.origin.x.round() as i32,
                    logical_y: b.origin.y.round() as i32,
                    logical_w: w.max(1),
                    logical_h: h.max(1),
                    physical_w_mm: w as f32 * 0.25,
                    physical_h_mm: h as f32 * 0.25,
                    dpi_scale: 1.0,
                    rotation: Rotation::Deg0,
                    connected: d.is_online(),
                }
            })
            .collect()
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
pub fn list_monitors() -> Vec<MonitorInfo> {
    vec![MonitorInfo {
        monitor_stable_id: "sim-primary".into(),
        logical_x: 0,
        logical_y: 0,
        logical_w: 1920,
        logical_h: 1080,
        physical_w_mm: 530.0,
        physical_h_mm: 300.0,
        dpi_scale: 1.0,
        rotation: Rotation::Deg0,
        connected: true,
    }]
}
