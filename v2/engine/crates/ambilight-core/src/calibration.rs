//! Wizard / calibration LED frames: STATIC_HOLD, full-brightness corner, padded count.

use crate::stream::{FLAG_CALIBRATION, FLAG_FAST, FLAG_RAW_LOW_LATENCY, FLAG_STATIC_HOLD};

pub const CORNER_COLOR: [u8; 3] = [0, 220, 255];
pub const COUNT_STEP_COLOR: [u8; 3] = [255, 255, 255];
/// ~12% — only when the whole strip is lit during LED-count.
pub const WHOLE_STRIP_CAP: u8 = 31;
/// ~5% neighbors so they do not overpower the tuned corner LED.
pub const NEIGHBOR_LEVEL: u8 = 13;

pub fn uses_calib_single(fw: &str) -> bool {
    let mut parts = fw.split('.');
    let major = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u32>().ok()).unwrap_or(0);
    major > 2 || (major == 2 && minor >= 2)
}

pub fn calib_stream_flags(fw: &str) -> u8 {
    let mut flags = FLAG_STATIC_HOLD | FLAG_FAST | FLAG_RAW_LOW_LATENCY;
    if uses_calib_single(fw) {
        flags |= FLAG_CALIBRATION;
    }
    flags
}

pub fn pad_strip(mut rgb: Vec<[u8; 3]>, strip_len: u16) -> Vec<[u8; 3]> {
    let n = strip_len.max(1) as usize;
    if rgb.len() > n {
        rgb.truncate(n);
    } else if rgb.len() < n {
        rgb.resize(n, [0, 0, 0]);
    }
    rgb
}

pub fn strip_len_for_preview(preview_count: u16, device_count: u16) -> u16 {
    preview_count.max(device_count).max(1).min(1000)
}

/// Light exactly one LED. Never shrinks the transmitted strip below `strip_len`.
pub fn single_led_frame(strip_len: u16, index: u16, color: [u8; 3]) -> Vec<[u8; 3]> {
    let n = strip_len.max(1);
    let mut rgb = vec![[0u8, 0, 0]; n as usize];
    let i = (index as usize).min(n as usize - 1);
    rgb[i] = color;
    rgb
}

pub fn count_step_frame(strip_len: u16, count: u16) -> Vec<[u8; 3]> {
    let last = count.saturating_sub(1);
    single_led_frame(strip_len, last, COUNT_STEP_COLOR)
}

pub fn corner_frame(strip_len: u16, index: u16, wrap: bool) -> Vec<[u8; 3]> {
    let n = strip_len.max(1);
    let mut rgb = vec![[0u8, 0, 0]; n as usize];
    let pin = (index as i32).clamp(0, n as i32 - 1);
    rgb[pin as usize] = CORNER_COLOR;
    let nn = n as i32;
    for d in [-2i32, -1, 1, 2] {
        let mut idx = pin + d;
        if wrap {
            idx = ((idx % nn) + nn) % nn;
        } else if idx < 0 || idx >= nn {
            continue;
        }
        rgb[idx as usize] = [NEIGHBOR_LEVEL, NEIGHBOR_LEVEL, NEIGHBOR_LEVEL];
    }
    rgb
}

pub fn whole_strip_capped(strip_len: u16, color: [u8; 3]) -> Vec<[u8; 3]> {
    let cap = |c: u8| ((c as u16 * WHOLE_STRIP_CAP as u16) / 255) as u8;
    vec![[cap(color[0]), cap(color[1]), cap(color[2])]; strip_len.max(1) as usize]
}

/// Calibration output is already linear 0–255; skip global brightness and gamma.
pub fn bypass_brightness_gamma(rgb: &[[u8; 3]]) -> Vec<[u8; 3]> {
    rgb.to_vec()
}
