pub struct Guard {
    #[cfg(windows)]
    handle: windows::Win32::Foundation::HANDLE,
    #[cfg(not(windows))]
    file: Option<std::fs::File>,
}

pub fn acquire() -> anyhow::Result<Guard> {
    acquire_impl()
}

#[cfg(windows)]
fn acquire_impl() -> anyhow::Result<Guard> {
    use windows::core::w;
    use windows::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows::Win32::System::Threading::CreateMutexW;

    unsafe {
        let handle = CreateMutexW(None, true, w!("Local\\AmbiLightV2Engine"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            anyhow::bail!("AmbiLight V2 engine is already running");
        }
        Ok(Guard { handle })
    }
}

#[cfg(windows)]
impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(self.handle);
        }
    }
}

#[cfg(not(windows))]
fn acquire_impl() -> anyhow::Result<Guard> {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    let dir = crate::config::config_dir();
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("engine.lock");
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .read(true)
        .open(&path)?;
    let rc = unsafe { libc_flock(file.as_raw_fd()) };
    if rc != 0 {
        anyhow::bail!("AmbiLight V2 engine is already running");
    }
    let _ = writeln!(file, "{}", std::process::id());
    Ok(Guard { file: Some(file) })
}

#[cfg(not(windows))]
unsafe fn libc_flock(fd: i32) -> i32 {
    extern "C" {
        fn flock(fd: i32, op: i32) -> i32;
    }
    const LOCK_EX: i32 = 2;
    const LOCK_NB: i32 = 4;
    flock(fd, LOCK_EX | LOCK_NB)
}

#[cfg(not(windows))]
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = self.file.take();
    }
}
