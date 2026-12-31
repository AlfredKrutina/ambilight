use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::mapping::{CornerAnchor, MonitorInfo, StripLayout};

/// One edge of a monitor. Percent of that monitor's capture size.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct SideMargin {
    /// Inward skip from the outer edge, 0..=45.
    pub offset_pct: f32,
    /// Band thickness after the offset, 1..=40.
    pub depth_pct: f32,
}

impl Default for SideMargin {
    fn default() -> Self {
        Self {
            offset_pct: 0.0,
            depth_pct: 8.0,
        }
    }
}

/// Per-monitor scan bands. Keyed by `monitor_stable_id` in config.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScanMargins {
    pub top: SideMargin,
    pub right: SideMargin,
    pub bottom: SideMargin,
    pub left: SideMargin,
}

impl Default for ScanMargins {
    fn default() -> Self {
        Self {
            top: SideMargin::default(),
            right: SideMargin::default(),
            bottom: SideMargin::default(),
            left: SideMargin::default(),
        }
    }
}

impl ScanMargins {
    pub fn side(&self, edge: Edge) -> SideMargin {
        match edge {
            Edge::Top => self.top,
            Edge::Right => self.right,
            Edge::Bottom => self.bottom,
            Edge::Left => self.left,
        }
    }

    pub fn side_mut(&mut self, edge: Edge) -> &mut SideMargin {
        match edge {
            Edge::Top => &mut self.top,
            Edge::Right => &mut self.right,
            Edge::Bottom => &mut self.bottom,
            Edge::Left => &mut self.left,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Right,
    Bottom,
    Left,
}

/// Inclusive-exclusive pixel rect in capture space of one monitor.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct LedSampleRect {
    pub monitor_stable_id: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

/// Cinema-only extra inward skip from letterbox, already converted to percent of the frame.
#[derive(Clone, Copy, Debug, Default)]
pub struct LetterboxPct {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

pub fn clamp_side(side: &mut SideMargin) {
    // Stored values are percent of the monitor edge. Pixel lengths (127, 536, …)
    // and negatives land in the legal percent window after this clamp.
    side.offset_pct = finite_or(side.offset_pct, 0.0).clamp(0.0, 45.0);
    side.depth_pct = finite_or(side.depth_pct, 8.0).clamp(1.0, 40.0);
    if side.offset_pct + side.depth_pct > 50.0 {
        side.depth_pct = (50.0 - side.offset_pct).clamp(1.0, 40.0);
        if side.offset_pct + side.depth_pct > 50.0 {
            side.offset_pct = (50.0 - side.depth_pct).clamp(0.0, 45.0);
        }
    }
}

/// Keep opposite bands from crossing the midline so rects never invert.
pub fn clamp_margins(m: &mut ScanMargins) {
    clamp_side(&mut m.top);
    clamp_side(&mut m.right);
    clamp_side(&mut m.bottom);
    clamp_side(&mut m.left);
    shrink_pair(&mut m.top, &mut m.bottom);
    shrink_pair(&mut m.left, &mut m.right);
}

fn shrink_pair(a: &mut SideMargin, b: &mut SideMargin) {
    let mut sum = a.offset_pct + a.depth_pct + b.offset_pct + b.depth_pct;
    if sum <= 100.0 {
        return;
    }
    let overflow = sum - 100.0;
    let da = a.depth_pct - 1.0;
    let db = b.depth_pct - 1.0;
    let depth_room = (da + db).max(0.0);
    if depth_room >= overflow {
        if depth_room > 0.0 {
            a.depth_pct = (a.depth_pct - overflow * (da / depth_room)).max(1.0);
            b.depth_pct = (b.depth_pct - overflow * (db / depth_room)).max(1.0);
        }
    } else {
        a.depth_pct = 1.0;
        b.depth_pct = 1.0;
        sum = a.offset_pct + a.depth_pct + b.offset_pct + b.depth_pct;
        if sum > 100.0 {
            let extra = sum - 100.0;
            let oa = a.offset_pct;
            let ob = b.offset_pct;
            let off_room = (oa + ob).max(0.001);
            a.offset_pct = (a.offset_pct - extra * (oa / off_room)).max(0.0);
            b.offset_pct = (b.offset_pct - extra * (ob / off_room)).max(0.0);
        }
    }
    clamp_side(a);
    clamp_side(b);
}

/// Cinema uses max(user, letterbox). Neutral/Gaming ignore letterbox.
/// User offset is never written back; this only affects the live LUT.
pub fn effective_margins(user: ScanMargins, cinema: bool, letterbox: LetterboxPct) -> ScanMargins {
    let mut m = user;
    clamp_margins(&mut m);
    if cinema {
        m.top.offset_pct = m.top.offset_pct.max(letterbox.top.clamp(0.0, 45.0));
        m.right.offset_pct = m.right.offset_pct.max(letterbox.right.clamp(0.0, 45.0));
        m.bottom.offset_pct = m.bottom.offset_pct.max(letterbox.bottom.clamp(0.0, 45.0));
        m.left.offset_pct = m.left.offset_pct.max(letterbox.left.clamp(0.0, 45.0));
        clamp_margins(&mut m);
    }
    m
}

pub fn pct_to_px(pct: f32, dim: u32) -> u32 {
    ((pct / 100.0) * dim.max(1) as f32).round().max(0.0) as u32
}

pub fn capture_size(mon: &MonitorInfo) -> (u32, u32) {
    // Windows rcMonitor / DXGI desktop coords already match the displayed orientation.
    (mon.logical_w.max(1) as u32, mon.logical_h.max(1) as u32)
}

/// Corner model: each side covers its full outer edge, including corner squares.
/// Adjacent LED rects on one edge abut with no holes. Corner pixels may be sampled
/// by the end LEDs of both meeting edges.
pub fn band_rect(mon_id: &str, fw: u32, fh: u32, edge: Edge, side: SideMargin) -> LedSampleRect {
    let fw = fw.max(1);
    let fh = fh.max(1);
    match edge {
        Edge::Top => {
            let y = pct_to_px(side.offset_pct, fh).min(fh.saturating_sub(1));
            let h = pct_to_px(side.depth_pct, fh).max(1).min(fh.saturating_sub(y).max(1));
            LedSampleRect {
                monitor_stable_id: mon_id.into(),
                x: 0,
                y,
                w: fw,
                h,
            }
        }
        Edge::Bottom => {
            let h = pct_to_px(side.depth_pct, fh).max(1).min(fh);
            let off = pct_to_px(side.offset_pct, fh);
            let y = fh.saturating_sub(off.saturating_add(h)).min(fh.saturating_sub(1));
            let h = h.min(fh.saturating_sub(y).max(1));
            LedSampleRect {
                monitor_stable_id: mon_id.into(),
                x: 0,
                y,
                w: fw,
                h,
            }
        }
        Edge::Left => {
            let x = pct_to_px(side.offset_pct, fw).min(fw.saturating_sub(1));
            let w = pct_to_px(side.depth_pct, fw).max(1).min(fw.saturating_sub(x).max(1));
            LedSampleRect {
                monitor_stable_id: mon_id.into(),
                x,
                y: 0,
                w,
                h: fh,
            }
        }
        Edge::Right => {
            let w = pct_to_px(side.depth_pct, fw).max(1).min(fw);
            let off = pct_to_px(side.offset_pct, fw);
            let x = fw.saturating_sub(off.saturating_add(w)).min(fw.saturating_sub(1));
            let w = w.min(fw.saturating_sub(x).max(1));
            LedSampleRect {
                monitor_stable_id: mon_id.into(),
                x,
                y: 0,
                w,
                h: fh,
            }
        }
    }
}

fn edge_from_corners(a: &CornerAnchor, b: &CornerAnchor) -> Option<(Edge, bool)> {
    let au = a.u;
    let av = a.v;
    let bu = b.u;
    let bv = b.v;
    if (av - bv).abs() < 0.25 && av < 0.25 && bv < 0.25 {
        return Some((Edge::Top, bu >= au));
    }
    if (av - bv).abs() < 0.25 && av > 0.75 && bv > 0.75 {
        return Some((Edge::Bottom, bu >= au));
    }
    if (au - bu).abs() < 0.25 && au < 0.25 && bu < 0.25 {
        return Some((Edge::Left, bv >= av));
    }
    if (au - bu).abs() < 0.25 && au > 0.75 && bu > 0.75 {
        return Some((Edge::Right, bv >= av));
    }
    None
}

fn split_band(band: &LedSampleRect, edge: Edge, index: u32, count: u32, forward: bool) -> LedSampleRect {
    let count = count.max(1);
    let i = if forward { index } else { count - 1 - index };
    match edge {
        Edge::Top | Edge::Bottom => {
            let x0 = band.x + (i * band.w) / count;
            let x1 = band.x + ((i + 1) * band.w) / count;
            LedSampleRect {
                monitor_stable_id: band.monitor_stable_id.clone(),
                x: x0,
                y: band.y,
                w: x1.saturating_sub(x0).max(1),
                h: band.h.max(1),
            }
        }
        Edge::Left | Edge::Right => {
            let y0 = band.y + (i * band.h) / count;
            let y1 = band.y + ((i + 1) * band.h) / count;
            LedSampleRect {
                monitor_stable_id: band.monitor_stable_id.clone(),
                x: band.x,
                y: y0,
                w: band.w.max(1),
                h: y1.saturating_sub(y0).max(1),
            }
        }
    }
}

fn monitor_margins<'a>(
    margins: &'a HashMap<String, ScanMargins>,
    id: &str,
) -> ScanMargins {
    margins.get(id).copied().unwrap_or_default()
}

fn closed_shape(shape: &str) -> bool {
    shape == "ring" || shape == "bridge"
}

/// LEDs that belong to the edge from corner `a` toward corner `b`.
/// The destination corner LED belongs to the next edge, except the last LED of an open strip.
fn segment_leds(
    a: u16,
    b: u16,
    led_count: u16,
    wrap: bool,
    include_b: bool,
) -> Vec<(u16, u32, u32)> {
    let mut leds = Vec::new();
    if wrap && b <= a {
        let count = (led_count.saturating_sub(a) as u32).saturating_add(b as u32);
        if count == 0 {
            return leds;
        }
        let mut idx = 0u32;
        for led in a..led_count {
            leds.push((led, idx, count));
            idx += 1;
        }
        for led in 0..b {
            leds.push((led, idx, count));
            idx += 1;
        }
        return leds;
    }
    let end = if include_b {
        b.saturating_add(1).min(led_count)
    } else {
        b.min(led_count)
    };
    if end <= a {
        return leds;
    }
    let count = (end - a) as u32;
    for (idx, led) in (a..end).enumerate() {
        leds.push((led, idx as u32, count.max(1)));
    }
    leds
}

/// Fill `out[led]` with a rect. `gap_leds` stay None.
/// Corners stay in strip-path order so start LED offset, CW/CCW and corner indices
/// pick the same screen segment the old edge ranges did.
pub fn fill_layout_rects(
    monitors: &[MonitorInfo],
    layout: &StripLayout,
    led_count: u16,
    margins: &HashMap<String, ScanMargins>,
    cinema: bool,
    letterbox: LetterboxPct,
    out: &mut [Option<LedSampleRect>],
) {
    if layout.corners.len() < 2 || led_count == 0 {
        return;
    }
    let gap = layout.gap_leds;
    let closed = closed_shape(&layout.shape);
    let n = layout.corners.len();
    let edge_n = if closed { n } else { n.saturating_sub(1) };
    for i in 0..edge_n {
        let a = &layout.corners[i];
        let b = &layout.corners[(i + 1) % n];
        let Some((edge, forward_uv)) = edge_from_corners(a, b) else {
            continue;
        };
        let wrap = closed && i + 1 == edge_n;
        let include_b = !closed && i + 1 == edge_n;
        let assigned = segment_leds(a.led_index, b.led_index, led_count, wrap, include_b);
        if assigned.is_empty() {
            continue;
        }
        let mon_id = if !a.monitor_stable_id.is_empty() {
            a.monitor_stable_id.clone()
        } else {
            b.monitor_stable_id.clone()
        };
        let Some(mon) = monitors.iter().find(|m| m.monitor_stable_id == mon_id) else {
            continue;
        };
        let (fw, fh) = capture_size(mon);
        let user = monitor_margins(margins, &mon_id);
        let live = effective_margins(user, cinema, letterbox);
        let band = band_rect(&mon_id, fw, fh, edge, live.side(edge));
        for (led, idx, span) in assigned {
            if (led as usize) >= out.len() {
                break;
            }
            if gap > 0 {
                let mid = layout.corner_2_led;
                if led > mid && led <= mid.saturating_add(gap) {
                    out[led as usize] = None;
                    continue;
                }
            }
            let mut rect = split_band(&band, edge, idx, span, forward_uv);
            rect.x = rect.x.min(fw.saturating_sub(1));
            rect.y = rect.y.min(fh.saturating_sub(1));
            rect.w = rect.w.min(fw.saturating_sub(rect.x)).max(1);
            rect.h = rect.h.min(fh.saturating_sub(rect.y)).max(1);
            out[led as usize] = Some(rect);
        }
        let _ = layout.clockwise;
    }
}

pub fn rect_from_point(mon: &MonitorInfo, px: u32, py: u32, depth_pct: f32) -> LedSampleRect {
    let (fw, fh) = capture_size(mon);
    let dw = pct_to_px(depth_pct.clamp(1.0, 40.0), fw).max(1);
    let dh = pct_to_px(depth_pct.clamp(1.0, 40.0), fh).max(1);
    let x = px.saturating_sub(dw / 2).min(fw.saturating_sub(1));
    let y = py.saturating_sub(dh / 2).min(fh.saturating_sub(1));
    LedSampleRect {
        monitor_stable_id: mon.monitor_stable_id.clone(),
        x,
        y,
        w: dw.min(fw.saturating_sub(x)).max(1),
        h: dh.min(fh.saturating_sub(y)).max(1),
    }
}

pub fn margins_for<'a>(
    map: &'a HashMap<String, ScanMargins>,
    id: &str,
) -> ScanMargins {
    map.get(id).copied().unwrap_or_default()
}
