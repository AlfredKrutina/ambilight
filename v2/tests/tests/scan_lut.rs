use std::collections::HashMap;

use ambilight_core::mapping::{
    build_sampling_lut_ex, default_corner_leds, MonitorInfo, Rotation, StripDevice,
};
use ambilight_core::scan::{clamp_margins, LetterboxPct, ScanMargins, SideMargin};
use ambilight_v2_tests::{MAGENTA, YELLOW};

fn monitor(id: &str, w: i32, h: i32) -> MonitorInfo {
    MonitorInfo {
        monitor_stable_id: id.into(),
        logical_x: 0,
        logical_y: 0,
        logical_w: w,
        logical_h: h,
        physical_w_mm: w as f32,
        physical_h_mm: h as f32,
        dpi_scale: 1.0,
        rotation: Rotation::Deg0,
        connected: true,
    }
}

fn youtube_frame(w: u32, h: u32) -> Vec<u8> {
    let mut rgb = vec![0u8; (w * h * 3) as usize];
    let mid = w / 2;
    for y in 0..h {
        for x in 0..w {
            let px = if x < mid { MAGENTA } else { YELLOW };
            let i = ((y * w + x) * 3) as usize;
            rgb[i] = px[0];
            rgb[i + 1] = px[1];
            rgb[i + 2] = px[2];
        }
    }
    rgb
}

fn median_u8(samples: &mut [u8]) -> u8 {
    let n = samples.len();
    if n == 0 {
        return 0;
    }
    let mid = n / 2;
    let (_, m, _) = samples.select_nth_unstable(mid);
    *m
}

fn median_rect(frame: &[u8], fw: u32, rect_x: u32, rect_y: u32, rect_w: u32, rect_h: u32) -> [u8; 3] {
    let mut rs = Vec::new();
    let mut gs = Vec::new();
    let mut bs = Vec::new();
    for y in rect_y..rect_y + rect_h {
        for x in rect_x..rect_x + rect_w {
            let i = ((y * fw + x) * 3) as usize;
            rs.push(frame[i]);
            gs.push(frame[i + 1]);
            bs.push(frame[i + 2]);
        }
    }
    [
        median_u8(&mut rs),
        median_u8(&mut gs),
        median_u8(&mut bs),
    ]
}

fn wild_margins(offset: f32, depth: f32) -> ScanMargins {
    let side = SideMargin {
        offset_pct: offset,
        depth_pct: depth,
    };
    ScanMargins {
        top: side,
        right: side,
        bottom: side,
        left: side,
    }
}

fn assert_clamped(m: &ScanMargins) {
    for side in [m.top, m.right, m.bottom, m.left] {
        assert!(side.offset_pct >= 0.0 && side.offset_pct <= 45.0, "{side:?}");
        assert!(side.depth_pct >= 1.0 && side.depth_pct <= 40.0, "{side:?}");
        assert!(side.offset_pct + side.depth_pct <= 50.0 + 1e-3, "{side:?}");
    }
    assert!(m.top.offset_pct + m.top.depth_pct + m.bottom.offset_pct + m.bottom.depth_pct <= 100.0 + 1e-3);
    assert!(m.left.offset_pct + m.left.depth_pct + m.right.offset_pct + m.right.depth_pct <= 100.0 + 1e-3);
}

fn run_monitor(id: &str, w: i32, h: i32, offset: f32, depth: f32) {
    let mon = monitor(id, w, h);
    let mut margins = wild_margins(offset, depth);
    clamp_margins(&mut margins);
    assert_clamped(&margins);

    let led_count = 106u16;
    let layout = default_corner_leds(led_count, "ring", &mon);
    let strip = StripDevice {
        device_id: "al-test".into(),
        led_count,
        segments: vec![],
        layout: Some(layout),
    };
    let mut map = HashMap::new();
    map.insert(id.to_string(), margins);
    let lut = build_sampling_lut_ex(
        std::slice::from_ref(&mon),
        std::slice::from_ref(&strip),
        &map,
        false,
        LetterboxPct::default(),
    );
    assert_eq!(lut.leds.len(), led_count as usize);
    let rects = lut.leds.iter().filter(|l| l.rect.is_some()).count();
    assert_eq!(rects, led_count as usize, "LUT must stay populated after clamp");

    let fw = w as u32;
    let fh = h as u32;
    let frame = youtube_frame(fw, fh);
    let mid = fw / 2;
    let mut left_ok = 0usize;
    let mut right_ok = 0usize;
    for (i, led) in lut.leds.iter().enumerate() {
        let rect = led.rect.as_ref().expect("rect");
        assert!(rect.x + rect.w <= fw, "LED {i} x overflow");
        assert!(rect.y + rect.h <= fh, "LED {i} y overflow");
        assert!(rect.w >= 1 && rect.h >= 1, "LED {i} empty band");
        let sampled = median_rect(&frame, fw, rect.x, rect.y, rect.w, rect.h);
        assert_ne!(sampled, [8, 6, 4], "LED {i} fallback");
        if rect.x + rect.w <= mid {
            assert_eq!(sampled, MAGENTA, "LED {i} left half");
            left_ok += 1;
        } else if rect.x >= mid {
            assert_eq!(sampled, YELLOW, "LED {i} right half");
            right_ok += 1;
        }
    }
    assert!(left_ok > 0, "expected left-half LEDs on {id}");
    assert!(right_ok > 0, "expected right-half LEDs on {id}");
}

#[test]
fn offset_depth_clamp_and_lut_on_16x9_and_21x9() {
    for (offset, depth) in [(536.0, 536.0), (-10.0, -10.0), (536.0, -10.0), (-10.0, 536.0)] {
        let mut m = wild_margins(offset, depth);
        clamp_margins(&mut m);
        assert_clamped(&m);
        run_monitor("sim-16x9", 1920, 1080, offset, depth);
        run_monitor("sim-21x9", 2560, 1080, offset, depth);
    }
}
