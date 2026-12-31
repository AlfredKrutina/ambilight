use crate::detector::ScreenProfile;

#[derive(Clone, Debug, Default)]
pub struct LetterboxState {
    pub top: u32,
    pub bottom: u32,
    pub left: u32,
    pub right: u32,
    pending_top: u32,
    pending_bottom: u32,
    pending_left: u32,
    pending_right: u32,
    pending_since_ms: u64,
    hold_ms: u64,
}

impl LetterboxState {
    pub fn new() -> Self {
        Self {
            hold_ms: 4000,
            ..Self::default()
        }
    }

    pub fn content_rect(&self, w: u32, h: u32) -> (u32, u32, u32, u32) {
        let x = self.left.min(w.saturating_sub(1));
        let y = self.top.min(h.saturating_sub(1));
        let cw = w.saturating_sub(self.left + self.right).max(1);
        let ch = h.saturating_sub(self.top + self.bottom).max(1);
        (x, y, cw, ch)
    }
}

fn row_dark(rgb: &[u8], w: u32, y: u32, thresh: u8) -> bool {
    let mut dark = 0u32;
    let mut n = 0u32;
    let step = (w / 48).max(1);
    let mut x = 0;
    while x < w {
        let i = ((y * w + x) * 3) as usize;
        if i + 2 < rgb.len() {
            let m = rgb[i].max(rgb[i + 1]).max(rgb[i + 2]);
            if m <= thresh {
                dark += 1;
            }
            n += 1;
        }
        x += step;
    }
    n > 0 && dark * 10 >= n * 9
}

fn col_dark(rgb: &[u8], w: u32, h: u32, x: u32, thresh: u8) -> bool {
    let mut dark = 0u32;
    let mut n = 0u32;
    let step = (h / 48).max(1);
    let mut y = 0;
    while y < h {
        let i = ((y * w + x) * 3) as usize;
        if i + 2 < rgb.len() {
            let m = rgb[i].max(rgb[i + 1]).max(rgb[i + 2]);
            if m <= thresh {
                dark += 1;
            }
            n += 1;
        }
        y += step;
    }
    n > 0 && dark * 10 >= n * 9
}

pub fn detect_letterbox(rgb: &[u8], w: u32, h: u32) -> (u32, u32, u32, u32) {
    if w < 16 || h < 16 || rgb.len() < (w * h * 3) as usize {
        return (0, 0, 0, 0);
    }
    let thresh = 18u8;
    let mut top = 0u32;
    while top + 1 < h / 3 && row_dark(rgb, w, top, thresh) {
        top += 1;
    }
    let mut bottom = 0u32;
    while bottom + 1 < h / 3 && row_dark(rgb, w, h - 1 - bottom, thresh) {
        bottom += 1;
    }
    let mut left = 0u32;
    while left + 1 < w / 3 && col_dark(rgb, w, h, left, thresh) {
        left += 1;
    }
    let mut right = 0u32;
    while right + 1 < w / 3 && col_dark(rgb, w, h, w - 1 - right, thresh) {
        right += 1;
    }
    if top < 8 {
        top = 0;
    }
    if bottom < 8 {
        bottom = 0;
    }
    if left < 8 {
        left = 0;
    }
    if right < 8 {
        right = 0;
    }
    (top, bottom, left, right)
}

impl LetterboxState {
    pub fn update(&mut self, rgb: &[u8], w: u32, h: u32, now_ms: u64, enable: bool) {
        if !enable {
            self.top = 0;
            self.bottom = 0;
            self.left = 0;
            self.right = 0;
            self.pending_since_ms = 0;
            return;
        }
        let (t, b, l, r) = detect_letterbox(rgb, w, h);
        if t == self.top && b == self.bottom && l == self.left && r == self.right {
            self.pending_since_ms = 0;
            return;
        }
        if t != self.pending_top
            || b != self.pending_bottom
            || l != self.pending_left
            || r != self.pending_right
        {
            self.pending_top = t;
            self.pending_bottom = b;
            self.pending_left = l;
            self.pending_right = r;
            self.pending_since_ms = now_ms;
            return;
        }
        if now_ms.saturating_sub(self.pending_since_ms) >= self.hold_ms {
            self.top = t;
            self.bottom = b;
            self.left = l;
            self.right = r;
            self.pending_since_ms = 0;
        }
    }
}

pub fn ema_rgb(prev: &[[u8; 3]], next: &[[u8; 3]], dt_ms: u32, tau_ms: u32) -> Vec<[u8; 3]> {
    if tau_ms == 0 || prev.len() != next.len() {
        return next.to_vec();
    }
    let dt = dt_ms.max(1) as f32;
    let tau = tau_ms as f32;
    let alpha = 1.0 - (-dt / tau).exp();
    prev.iter()
        .zip(next.iter())
        .map(|(p, n)| {
            [
                (p[0] as f32 + (n[0] as f32 - p[0] as f32) * alpha).round() as u8,
                (p[1] as f32 + (n[1] as f32 - p[1] as f32) * alpha).round() as u8,
                (p[2] as f32 + (n[2] as f32 - p[2] as f32) * alpha).round() as u8,
            ]
        })
        .collect()
}

pub fn cinema_grade(rgb: &[[u8; 3]]) -> Vec<[u8; 3]> {
    rgb.iter()
        .map(|p| {
            let gamma = |c: u8| -> u8 {
                let x = (c as f32 / 255.0).powf(0.92);
                (x * 255.0).round().clamp(0.0, 255.0) as u8
            };
            let r = gamma(p[0]) as f32;
            let g = gamma(p[1]) as f32;
            let b = gamma(p[2]) as f32;
            let avg = (r + g + b) / 3.0;
            let sat = 1.08;
            [
                (avg + (r - avg) * sat).round().clamp(0.0, 255.0) as u8,
                (avg + (g - avg) * sat).round().clamp(0.0, 255.0) as u8,
                (avg + (b - avg) * sat).round().clamp(0.0, 255.0) as u8,
            ]
        })
        .collect()
}

pub fn apply_profile_rgb(
    profile: ScreenProfile,
    sampled: Vec<[u8; 3]>,
    prev: &[[u8; 3]],
    dt_ms: u32,
) -> Vec<[u8; 3]> {
    let graded = if profile == ScreenProfile::Cinema {
        cinema_grade(&sampled)
    } else {
        sampled
    };
    let smoothed = ema_rgb(prev, &graded, dt_ms, profile.ema_ms());
    if profile == ScreenProfile::Gaming {
        smoothed
    } else {
        apply_settled_hysteresis(prev, smoothed, 2)
    }
}

/// Hold the previous pixel when every channel moved by at most `max_step`.
fn apply_settled_hysteresis(prev: &[[u8; 3]], next: Vec<[u8; 3]>, max_step: u8) -> Vec<[u8; 3]> {
    if prev.len() != next.len() || max_step == 0 {
        return next;
    }
    next.into_iter()
        .zip(prev.iter())
        .map(|(n, p)| {
            let delta = n[0]
                .abs_diff(p[0])
                .max(n[1].abs_diff(p[1]))
                .max(n[2].abs_diff(p[2]));
            if delta <= max_step {
                *p
            } else {
                n
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_deadzone_holds_one_step_noise() {
        let prev = vec![[10, 10, 10]];
        let next = apply_profile_rgb(crate::detector::ScreenProfile::Neutral, vec![[11, 10, 12]], &prev, 50);
        assert_eq!(next, prev);
    }

    #[test]
    fn letterbox_detects_top_bottom_bars() {
        let w = 64u32;
        let h = 36u32;
        let mut rgb = vec![40u8; (w * h * 3) as usize];
        for y in 0..10 {
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                rgb[i] = 0;
                rgb[i + 1] = 0;
                rgb[i + 2] = 0;
            }
        }
        for y in (h - 10)..h {
            for x in 0..w {
                let i = ((y * w + x) * 3) as usize;
                rgb[i] = 0;
                rgb[i + 1] = 0;
                rgb[i + 2] = 0;
            }
        }
        let (t, b, l, r) = detect_letterbox(&rgb, w, h);
        assert!(t >= 8);
        assert!(b >= 8);
        assert_eq!(l, 0);
        assert_eq!(r, 0);
    }

    #[test]
    fn gaming_ema_passthrough() {
        let prev = vec![[0, 0, 0]; 2];
        let next = vec![[10, 20, 30]; 2];
        let out = apply_profile_rgb(ScreenProfile::Gaming, next.clone(), &prev, 16);
        assert_eq!(out, next);
    }

    #[test]
    fn settled_hysteresis_holds_two_step_noise() {
        let prev = vec![[100, 80, 60]];
        let next = apply_profile_rgb(
            crate::detector::ScreenProfile::Neutral,
            vec![[101, 81, 59]],
            &prev,
            50,
        );
        assert_eq!(next, prev);
    }

    #[test]
    fn gaming_does_not_hold_one_step_noise() {
        let prev = vec![[10, 20, 30]];
        let next = vec![[11, 20, 30]];
        let out = apply_profile_rgb(ScreenProfile::Gaming, next.clone(), &prev, 16);
        assert_eq!(out, next);
    }
}
