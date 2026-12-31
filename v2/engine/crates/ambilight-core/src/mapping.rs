use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::scan::{fill_layout_rects, rect_from_point, LedSampleRect, LetterboxPct, ScanMargins};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rotation {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Rotation {
    pub fn from_degrees(d: i32) -> Self {
        match ((d % 360) + 360) % 360 {
            90 => Self::Deg90,
            180 => Self::Deg180,
            270 => Self::Deg270,
            _ => Self::Deg0,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub monitor_stable_id: String,
    pub logical_x: i32,
    pub logical_y: i32,
    pub logical_w: i32,
    pub logical_h: i32,
    pub physical_w_mm: f32,
    pub physical_h_mm: f32,
    pub dpi_scale: f32,
    pub rotation: Rotation,
    pub connected: bool,
}

impl MonitorInfo {
    pub fn contains_logical(&self, x: f32, y: f32) -> bool {
        x >= self.logical_x as f32
            && y >= self.logical_y as f32
            && x < (self.logical_x + self.logical_w) as f32
            && y < (self.logical_y + self.logical_h) as f32
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnchorPoint {
    pub led_index: u16,
    pub monitor_stable_id: String,
    pub u: f32,
    pub v: f32,
    pub sample_depth: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CanvasPos {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripSegment {
    pub start_led: u16,
    pub led_count: u16,
    pub reverse: bool,
    pub anchors: Vec<AnchorPoint>,
    pub canvas: Option<(CanvasPos, CanvasPos)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripDevice {
    pub device_id: String,
    pub led_count: u16,
    pub segments: Vec<StripSegment>,
    #[serde(default)]
    pub layout: Option<StripLayout>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CornerAnchor {
    pub led_index: u16,
    pub monitor_stable_id: String,
    pub corner: String,
    pub u: f32,
    pub v: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StripLayout {
    pub shape: String,
    pub clockwise: bool,
    pub start_corner: String,
    pub start_led: u16,
    pub corner_1_led: u16,
    pub corner_2_led: u16,
    #[serde(default)]
    pub corner_3_led: u16,
    #[serde(default)]
    pub end_led: u16,
    #[serde(default)]
    pub gap_leds: u16,
    #[serde(default)]
    pub monitor_ids: Vec<String>,
    #[serde(default)]
    pub corners: Vec<CornerAnchor>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SampleTap {
    pub monitor_stable_id: String,
    pub px: u32,
    pub py: u32,
    pub weight: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct LedSample {
    pub taps: Vec<SampleTap>,
    #[serde(default)]
    pub rect: Option<LedSampleRect>,
    pub fallback_ambient: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SamplingLut {
    pub leds: Vec<LedSample>,
}

fn rotate_uv(u: f32, v: f32, rot: Rotation) -> (f32, f32) {
    match rot {
        Rotation::Deg0 => (u, v),
        Rotation::Deg90 => (v, 1.0 - u),
        Rotation::Deg180 => (1.0 - u, 1.0 - v),
        Rotation::Deg270 => (1.0 - v, u),
    }
}

fn monitor_by_id<'a>(mons: &'a [MonitorInfo], id: &str) -> Option<&'a MonitorInfo> {
    mons.iter().find(|m| m.monitor_stable_id == id)
}

fn nearest_connected<'a>(
    mons: &'a [MonitorInfo],
    from: Option<&MonitorInfo>,
) -> Option<&'a MonitorInfo> {
    let connected: Vec<&MonitorInfo> = mons.iter().filter(|m| m.connected).collect();
    if connected.is_empty() {
        return None;
    }
    let Some(src) = from else {
        return connected.first().copied();
    };
    let sx = src.logical_x as f32 + src.logical_w as f32 * 0.5;
    let sy = src.logical_y as f32 + src.logical_h as f32 * 0.5;
    connected.into_iter().min_by(|a, b| {
        let da = {
            let ax = a.logical_x as f32 + a.logical_w as f32 * 0.5;
            let ay = a.logical_y as f32 + a.logical_h as f32 * 0.5;
            (ax - sx).hypot(ay - sy)
        };
        let db = {
            let bx = b.logical_x as f32 + b.logical_w as f32 * 0.5;
            let by = b.logical_y as f32 + b.logical_h as f32 * 0.5;
            (bx - sx).hypot(by - sy)
        };
        da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
    })
}

fn uv_to_pixel(mon: &MonitorInfo, u: f32, v: f32) -> (u32, u32) {
    let (uu, vv) = rotate_uv(u.clamp(0.0, 1.0), v.clamp(0.0, 1.0), mon.rotation);
    let w = (mon.logical_w as f32 * mon.dpi_scale).max(1.0);
    let h = (mon.logical_h as f32 * mon.dpi_scale).max(1.0);
    let px = (uu * (w - 1.0)).round() as u32;
    let py = (vv * (h - 1.0)).round() as u32;
    (px, py)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn sample_for_anchor(mons: &[MonitorInfo], anchor: &AnchorPoint) -> LedSample {
    let original = monitor_by_id(mons, &anchor.monitor_stable_id);
    let live = original.filter(|m| m.connected);
    let target = live.or_else(|| nearest_connected(mons, original));
    let Some(mon) = target else {
        return LedSample {
            taps: vec![],
            rect: None,
            fallback_ambient: true,
        };
    };
    let depth = anchor.sample_depth.clamp(0.01, 0.45);
    let (u, v) = (anchor.u, anchor.v);
    let inward_u = if u < 0.5 { depth } else { 1.0 - depth };
    let inward_v = if v < 0.5 { depth } else { 1.0 - depth };
    let su = if (u - 0.5).abs() > (v - 0.5).abs() {
        inward_u
    } else {
        u
    };
    let sv = if (v - 0.5).abs() >= (u - 0.5).abs() {
        inward_v
    } else {
        v
    };
    let (px, py) = uv_to_pixel(mon, su, sv);
    LedSample {
        taps: vec![SampleTap {
            monitor_stable_id: mon.monitor_stable_id.clone(),
            px,
            py,
            weight: 1.0,
        }],
        rect: Some(rect_from_point(mon, px, py, depth * 100.0)),
        fallback_ambient: live.is_none(),
    }
}

fn interpolate_segment(seg: &StripSegment, led: u16) -> Option<AnchorPoint> {
    if seg.anchors.is_empty() {
        return None;
    }
    let mut anchors = seg.anchors.clone();
    anchors.sort_by_key(|a| a.led_index);
    if anchors.len() == 1 {
        return Some(anchors[0].clone());
    }
    let first = &anchors[0];
    let last = anchors.last().unwrap();
    if led <= first.led_index {
        return Some(first.clone());
    }
    if led >= last.led_index {
        return Some(last.clone());
    }
    for w in anchors.windows(2) {
        let a = &w[0];
        let b = &w[1];
        if led >= a.led_index && led <= b.led_index {
            let span = (b.led_index - a.led_index).max(1) as f32;
            let t = (led - a.led_index) as f32 / span;
            let monitor = if t < 0.5 {
                a.monitor_stable_id.clone()
            } else {
                b.monitor_stable_id.clone()
            };
            return Some(AnchorPoint {
                led_index: led,
                monitor_stable_id: monitor,
                u: lerp(a.u, b.u, t),
                v: lerp(a.v, b.v, t),
                sample_depth: lerp(a.sample_depth, b.sample_depth, t),
            });
        }
    }
    Some(last.clone())
}

pub fn monitor_aspect(mon: &MonitorInfo) -> (f32, f32) {
    let mut w = if mon.physical_w_mm > 1.0 {
        mon.physical_w_mm
    } else {
        mon.logical_w.max(1) as f32
    };
    let mut h = if mon.physical_h_mm > 1.0 {
        mon.physical_h_mm
    } else {
        mon.logical_h.max(1) as f32
    };
    if matches!(mon.rotation, Rotation::Deg90 | Rotation::Deg270) {
        std::mem::swap(&mut w, &mut h);
    }
    (w.max(1.0), h.max(1.0))
}

pub fn aspect_label(mon: &MonitorInfo) -> String {
    let (w, h) = monitor_aspect(mon);
    let r = w / h;
    let candidates = [
        (21.0 / 9.0, "21:9"),
        (32.0 / 9.0, "32:9"),
        (16.0 / 9.0, "16:9"),
        (16.0 / 10.0, "16:10"),
        (4.0 / 3.0, "4:3"),
        (9.0 / 16.0, "9:16"),
        (9.0 / 21.0, "9:21"),
    ];
    candidates
        .iter()
        .min_by(|a, b| {
            (a.0 - r)
                .abs()
                .partial_cmp(&(b.0 - r).abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| c.1.to_string())
        .unwrap_or_else(|| format!("{:.2}:1", r))
}

fn edge_lens(shape: &str, w: f32, h: f32) -> Vec<f32> {
    match shape {
        "edge" | "desk" => vec![w],
        "l" => vec![w, h],
        "u" => vec![h, w, h],
        _ => vec![w, h, w, h],
    }
}

fn distribute(count: u16, lens: &[f32]) -> Vec<u16> {
    let n = lens.len().max(1);
    if count == 0 {
        return vec![0; n];
    }
    let total: f32 = lens.iter().sum::<f32>().max(1.0);
    let mut raw: Vec<u16> = lens
        .iter()
        .map(|l| ((count as f32) * (*l / total)).round().max(1.0) as u16)
        .collect();
    let mut sum: i32 = raw.iter().map(|v| *v as i32).sum();
    while sum > count as i32 {
        if let Some((i, _)) = raw.iter().enumerate().max_by_key(|(_, v)| **v) {
            if raw[i] > 1 {
                raw[i] -= 1;
                sum -= 1;
            } else {
                break;
            }
        } else {
            break;
        }
    }
    while sum < count as i32 {
        if let Some((i, _)) = lens.iter().enumerate().max_by(|a, b| {
            a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            raw[i] += 1;
            sum += 1;
        } else {
            break;
        }
    }
    raw
}

fn corner_uv(name: &str) -> (f32, f32) {
    match name {
        "tr" => (1.0, 0.0),
        "br" => (1.0, 1.0),
        "bl" => (0.0, 1.0),
        _ => (0.0, 0.0),
    }
}

fn ordered_corners(start: &str, clockwise: bool, shape: &str) -> Vec<&'static str> {
    let cw = ["tl", "tr", "br", "bl"];
    let mut order: Vec<&str> = if clockwise {
        cw.to_vec()
    } else {
        cw.iter().rev().copied().collect()
    };
    let i = order.iter().position(|c| *c == start).unwrap_or(0);
    order.rotate_left(i);
    match shape {
        "l" => order.into_iter().take(3).collect(),
        "edge" | "desk" => {
            if start == "tl" || start == "tr" {
                if clockwise {
                    vec!["tl", "tr"]
                } else {
                    vec!["tr", "tl"]
                }
            } else if clockwise {
                vec!["bl", "br"]
            } else {
                vec!["br", "bl"]
            }
        }
        _ => order,
    }
}

fn edge_len_between(a: &str, b: &str, w: f32, h: f32) -> f32 {
    let horiz = matches!((a, b), ("tl", "tr") | ("tr", "tl") | ("bl", "br") | ("br", "bl"));
    if horiz {
        w
    } else {
        h
    }
}

fn layout_from_corners(
    shape: &str,
    clockwise: bool,
    start: &str,
    mon: &MonitorInfo,
    corners: Vec<CornerAnchor>,
    led_count: u16,
) -> StripLayout {
    let corner_1 = corners.get(1).map(|c| c.led_index).unwrap_or(0);
    let corner_2 = corners.get(2).map(|c| c.led_index).unwrap_or(corner_1);
    let corner_3 = corners.get(3).map(|c| c.led_index).unwrap_or(corner_2);
    StripLayout {
        shape: shape.into(),
        clockwise,
        start_corner: start.into(),
        start_led: 0,
        corner_1_led: corner_1,
        corner_2_led: corner_2,
        corner_3_led: corner_3,
        end_led: led_count.saturating_sub(1),
        gap_leds: 0,
        monitor_ids: vec![mon.monitor_stable_id.clone()],
        corners,
    }
}

/// Default corner LED indices from real aspect ratio. Never 25/25/25/25 on 16:9 or 21:9.
pub fn default_corner_leds(led_count: u16, shape: &str, mon: &MonitorInfo) -> StripLayout {
    default_corner_leds_ex(led_count, shape, mon, "tl", true)
}

pub fn default_corner_leds_ex(
    led_count: u16,
    shape: &str,
    mon: &MonitorInfo,
    start: &str,
    clockwise: bool,
) -> StripLayout {
    let (w, h) = monitor_aspect(mon);
    let names = ordered_corners(start, clockwise, shape);
    let closed = shape == "ring" || shape == "bridge";
    let edge_n = if closed {
        names.len()
    } else {
        names.len().saturating_sub(1)
    };
    let mut lens = Vec::new();
    for i in 0..edge_n {
        let a = names[i];
        let b = names[(i + 1) % names.len()];
        lens.push(edge_len_between(a, b, w, h));
    }
    if lens.is_empty() {
        lens.push(w);
    }
    let counts = distribute(led_count.max(1), &lens);
    let mut corners = Vec::new();
    let (u0, v0) = corner_uv(names[0]);
    corners.push(CornerAnchor {
        led_index: 0,
        monitor_stable_id: mon.monitor_stable_id.clone(),
        corner: names[0].into(),
        u: u0,
        v: v0,
    });
    let mut idx = 0u16;
    for (i, c) in counts.iter().enumerate() {
        idx = idx.saturating_add(*c);
        if closed && i + 1 == counts.len() {
            break;
        }
        let last_open = !closed && i + 1 == counts.len();
        let led = if last_open {
            led_count.saturating_sub(1)
        } else {
            idx.min(led_count.saturating_sub(1))
        };
        let name = names.get(i + 1).copied().unwrap_or(names[0]);
        let (u, v) = corner_uv(name);
        corners.push(CornerAnchor {
            led_index: led,
            monitor_stable_id: mon.monitor_stable_id.clone(),
            corner: name.into(),
            u,
            v,
        });
    }
    layout_from_corners(shape, clockwise, start, mon, corners, led_count.max(1))
}

/// Keep one coherent mapping: start LED may be offset, open end at led_count-1, rising corner indices.
pub fn normalize_layout(layout: &mut StripLayout, led_count: u16) {
    let n = led_count.max(1);
    if layout.corners.len() < 2 {
        return;
    }
    layout.end_led = n.saturating_sub(1);
    if let Some(first) = layout.corners.first_mut() {
        first.led_index = first.led_index.min(n.saturating_sub(1));
    }
    let closed = layout.shape == "ring" || layout.shape == "bridge";
    if closed && layout.corners.len() >= 3 {
        let first_name = layout.corners[0].corner.clone();
        if layout
            .corners
            .last()
            .map(|c| c.corner == first_name)
            .unwrap_or(false)
        {
            layout.corners.pop();
        }
    }
    if !closed {
        if let Some(last) = layout.corners.last_mut() {
            last.led_index = n.saturating_sub(1);
        }
    }
    for i in 1..layout.corners.len() {
        let prev = layout.corners[i - 1].led_index;
        let max_here = if !closed && i + 1 == layout.corners.len() {
            n.saturating_sub(1)
        } else {
            n.saturating_sub(1)
                .saturating_sub((layout.corners.len() - 1 - i) as u16)
        };
        if layout.corners[i].led_index <= prev {
            layout.corners[i].led_index = prev.saturating_add(1).min(max_here);
        } else {
            layout.corners[i].led_index = layout.corners[i].led_index.min(max_here);
        }
    }
    if layout.corners.len() > 1 {
        let second = layout.corners[1].led_index;
        if let Some(first) = layout.corners.first_mut() {
            if first.led_index >= second {
                first.led_index = second.saturating_sub(1);
            }
        }
    }
    layout.start_led = layout.corners.first().map(|c| c.led_index).unwrap_or(0);
    layout.corner_1_led = layout.corners.get(1).map(|c| c.led_index).unwrap_or(0);
    layout.corner_2_led = layout
        .corners
        .get(2)
        .map(|c| c.led_index)
        .unwrap_or(layout.corner_1_led);
    layout.corner_3_led = layout
        .corners
        .get(3)
        .map(|c| c.led_index)
        .unwrap_or(layout.corner_2_led);
}

/// Scale corner LED indices from one strip length to another, then normalize.
pub fn rescale_layout_count(layout: &mut StripLayout, old_count: u16, new_count: u16) {
    let old_n = old_count.max(1) as u32;
    let new_n = new_count.max(1);
    if old_count.max(1) != new_n {
        for corner in &mut layout.corners {
            let scaled = ((corner.led_index as u32 * new_n as u32) + old_n / 2) / old_n;
            corner.led_index = (scaled as u16).min(new_n.saturating_sub(1));
        }
    }
    normalize_layout(layout, new_n);
}

/// Keep strip.led_count aligned with the lamp and scale corners instead of clamping them.
pub fn align_strip_to_led_count(strip: &mut StripDevice, led_count: u16) {
    let new_n = led_count.max(1);
    let old_n = strip.led_count.max(1);
    if let Some(layout) = strip.layout.as_mut() {
        if old_n != new_n {
            rescale_layout_count(layout, old_n, new_n);
        } else {
            normalize_layout(layout, new_n);
        }
    }
    strip.led_count = new_n;
}

fn uv_on_edge(a: &CornerAnchor, b: &CornerAnchor, t: f32) -> (f32, f32, String) {
    (
        lerp(a.u, b.u, t),
        lerp(a.v, b.v, t),
        if t < 0.5 {
            a.monitor_stable_id.clone()
        } else {
            b.monitor_stable_id.clone()
        },
    )
}

fn sample_layout_led(
    monitors: &[MonitorInfo],
    layout: &StripLayout,
    led: u16,
    led_count: u16,
) -> LedSample {
    if layout.corners.len() < 2 {
        return LedSample {
            taps: vec![],
            rect: None,
            fallback_ambient: true,
        };
    }
    let gap = layout.gap_leds;
    if gap > 0 {
        let mid = layout.corner_2_led;
        if led > mid && led <= mid.saturating_add(gap) {
            return LedSample {
                taps: vec![],
                rect: None,
                fallback_ambient: true,
            };
        }
    }
    let closed = layout.shape == "ring" || layout.shape == "bridge";
    let corners = &layout.corners;
    let n = corners.len();
    if !closed {
        let start = corners[0].led_index;
        let end = corners[n - 1].led_index;
        if led < start || led > end {
            return LedSample {
                taps: vec![],
                rect: None,
                fallback_ambient: true,
            };
        }
    }
    let edge_n = if closed { n } else { n.saturating_sub(1) };
    for i in 0..edge_n {
        let a = &corners[i];
        let b = &corners[(i + 1) % n];
        let wrap = closed && i + 1 == edge_n && b.led_index <= a.led_index;
        let on_edge = if wrap {
            led >= a.led_index || led < b.led_index
        } else if !closed && i + 1 == edge_n {
            led >= a.led_index && led <= b.led_index
        } else {
            led >= a.led_index && led < b.led_index
        };
        if !on_edge {
            continue;
        }
        let (span, dist) = if wrap {
            let span = (led_count.saturating_sub(a.led_index) as u32)
                .saturating_add(b.led_index as u32)
                .max(1) as f32;
            let dist = if led >= a.led_index {
                (led - a.led_index) as f32
            } else {
                (led_count.saturating_sub(a.led_index) as u32).saturating_add(led as u32) as f32
            };
            (span, dist)
        } else {
            let span = (b.led_index.saturating_sub(a.led_index)).max(1) as f32;
            (span, led.saturating_sub(a.led_index) as f32)
        };
        let t = (dist / span).clamp(0.0, 1.0);
        let (u, v, mon_id) = uv_on_edge(a, b, t);
        return sample_for_anchor(
            monitors,
            &AnchorPoint {
                led_index: led,
                monitor_stable_id: mon_id,
                u,
                v,
                sample_depth: 0.08,
            },
        );
    }
    sample_for_anchor(
        monitors,
        &AnchorPoint {
            led_index: led,
            monitor_stable_id: corners[0].monitor_stable_id.clone(),
            u: corners[0].u,
            v: corners[0].v,
            sample_depth: 0.08,
        },
    )
}

/// Precompute per-LED sample taps. Live streaming must not redo geometry.
pub fn build_sampling_lut(monitors: &[MonitorInfo], strips: &[StripDevice]) -> SamplingLut {
    build_sampling_lut_ex(monitors, strips, &HashMap::new(), false, LetterboxPct::default())
}

pub fn build_sampling_lut_ex(
    monitors: &[MonitorInfo],
    strips: &[StripDevice],
    margins: &HashMap<String, ScanMargins>,
    cinema: bool,
    letterbox: LetterboxPct,
) -> SamplingLut {
    let mut max_led = 0u16;
    for s in strips {
        max_led = max_led.max(s.led_count);
    }
    let mut leds = vec![LedSample::default(); max_led as usize];
    for strip in strips {
        if let Some(layout) = &strip.layout {
            let mut layout = layout.clone();
            normalize_layout(&mut layout, strip.led_count);
            for led in 0..strip.led_count {
                if (led as usize) < leds.len() {
                    leds[led as usize] = sample_layout_led(monitors, &layout, led, strip.led_count);
                }
            }
            let mut rects = vec![None; leds.len()];
            fill_layout_rects(
                monitors,
                &layout,
                strip.led_count,
                margins,
                cinema,
                letterbox,
                &mut rects,
            );
            for led in 0..strip.led_count {
                let i = led as usize;
                if i >= leds.len() {
                    break;
                }
                if leds[i].taps.is_empty() {
                    leds[i].rect = None;
                    continue;
                }
                if let Some(rect) = rects[i].clone() {
                    let cx = rect.x + rect.w / 2;
                    let cy = rect.y + rect.h / 2;
                    leds[i].taps = vec![SampleTap {
                        monitor_stable_id: rect.monitor_stable_id.clone(),
                        px: cx,
                        py: cy,
                        weight: 1.0,
                    }];
                    leds[i].rect = Some(rect);
                }
            }
            continue;
        }
        for seg in &strip.segments {
            for i in 0..seg.led_count {
                let logical = if seg.reverse {
                    seg.start_led + (seg.led_count - 1 - i)
                } else {
                    seg.start_led + i
                };
                if logical as usize >= leds.len() {
                    continue;
                }
                if let Some(anchor) = interpolate_segment(seg, logical) {
                    leds[logical as usize] = sample_for_anchor(monitors, &anchor);
                } else if let Some((a, b)) = &seg.canvas {
                    let t = if seg.led_count <= 1 {
                        0.0
                    } else {
                        i as f32 / (seg.led_count - 1) as f32
                    };
                    let x = lerp(a.x, b.x, t);
                    let y = lerp(a.y, b.y, t);
                    if let Some(mon) = monitors
                        .iter()
                        .find(|m| m.connected && m.contains_logical(x, y))
                    {
                        let u = (x - mon.logical_x as f32) / mon.logical_w.max(1) as f32;
                        let v = (y - mon.logical_y as f32) / mon.logical_h.max(1) as f32;
                        leds[logical as usize] = sample_for_anchor(
                            monitors,
                            &AnchorPoint {
                                led_index: logical,
                                monitor_stable_id: mon.monitor_stable_id.clone(),
                                u,
                                v,
                                sample_depth: 0.08,
                            },
                        );
                    } else {
                        leds[logical as usize] = LedSample {
                            taps: vec![],
                            rect: None,
                            fallback_ambient: true,
                        };
                    }
                }
            }
        }
    }
    SamplingLut { leds }
}

pub fn chase_index(led_count: u16, tick: u32) -> u16 {
    if led_count == 0 {
        0
    } else {
        (tick % led_count as u32) as u16
    }
}

/// True when Screen sampling would emit empty rects (no corners, no anchors, no canvas).
pub fn strip_geometry_empty(strip: &StripDevice) -> bool {
    if let Some(layout) = &strip.layout {
        if layout.corners.len() >= 2 {
            return false;
        }
    }
    strip.segments.iter().all(|s| s.anchors.is_empty() && s.canvas.is_none())
}

/// Safe TV-ring around one monitor so the LUT is never empty after a missing layout.
pub fn default_strip_for_monitor(device_id: &str, led_count: u16, mon: &MonitorInfo) -> StripDevice {
    let count = led_count.max(1);
    StripDevice {
        device_id: device_id.to_string(),
        led_count: count,
        segments: vec![],
        layout: Some(default_corner_leds(count, "ring", mon)),
    }
}

/// Fill missing strip geometry from live monitors. Does not overwrite a real layout.
pub fn ensure_default_layouts(
    monitors: &[MonitorInfo],
    strips: &mut Vec<StripDevice>,
    devices: &[(String, u16)],
) {
    let Some(mon) = monitors.iter().find(|m| m.connected).or_else(|| monitors.first()) else {
        return;
    };
    if strips.is_empty() {
        for (id, count) in devices {
            if id.is_empty() {
                continue;
            }
            strips.push(default_strip_for_monitor(id, (*count).max(1), mon));
        }
        if strips.is_empty() {
            strips.push(default_strip_for_monitor("default", 60, mon));
        }
        return;
    }
    for strip in strips.iter_mut() {
        if strip.led_count == 0 {
            if let Some((_, count)) = devices.iter().find(|(id, _)| id == &strip.device_id) {
                strip.led_count = (*count).max(1);
            } else {
                strip.led_count = 60;
            }
        }
        if strip_geometry_empty(strip) {
            strip.layout = Some(default_corner_leds(strip.led_count.max(1), "ring", mon));
            strip.segments.clear();
        }
    }
}
