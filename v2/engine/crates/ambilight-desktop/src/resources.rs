use ambilight_core::governor::GovernorSample;

#[derive(Clone, Debug, Default)]
pub struct ProcessSample {
    pub cpu_pct: f32,
    pub ram_mb: f32,
}

pub fn sample_process() -> ProcessSample {
    sample_process_impl()
}

pub fn sample_governor(capture_ms: f32, dropped: u32) -> GovernorSample {
    let p = sample_process();
    GovernorSample {
        engine_cpu_pct: p.cpu_pct,
        engine_ram_mb: p.ram_mb,
        capture_ms,
        dropped_frames: dropped,
        pc_cpu_pct: p.cpu_pct,
        on_battery: on_battery(),
    }
}

#[cfg(windows)]
fn sample_process_impl() -> ProcessSample {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};

    unsafe {
        let proc = GetCurrentProcess();
        let mut creation = FILETIME::default();
        let mut exit = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let _ = GetProcessTimes(proc, &mut creation, &mut exit, &mut kernel, &mut user);
        let mut mem = PROCESS_MEMORY_COUNTERS::default();
        mem.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let _ = GetProcessMemoryInfo(proc, &mut mem, mem.cb);
        ProcessSample {
            cpu_pct: 0.0,
            ram_mb: mem.WorkingSetSize as f32 / (1024.0 * 1024.0),
        }
    }
}

#[cfg(windows)]
fn on_battery() -> bool {
    use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    unsafe {
        let mut st = SYSTEM_POWER_STATUS::default();
        if GetSystemPowerStatus(&mut st).is_ok() {
            return st.ACLineStatus == 0;
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn sample_process_impl() -> ProcessSample {
    let pid = std::process::id().to_string();
    let ram_mb = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<f32>().ok())
        .map(|kb| kb / 1024.0)
        .unwrap_or(0.0);
    ProcessSample { cpu_pct: 0.0, ram_mb }
}

#[cfg(target_os = "macos")]
fn on_battery() -> bool {
    false
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn sample_process_impl() -> ProcessSample {
    ProcessSample {
        cpu_pct: 1.0,
        ram_mb: 32.0,
    }
}

#[cfg(all(not(windows), not(target_os = "macos")))]
fn on_battery() -> bool {
    false
}
