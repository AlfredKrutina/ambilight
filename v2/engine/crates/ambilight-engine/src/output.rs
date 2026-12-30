use std::collections::HashMap;
use std::net::UdpSocket;
use std::sync::atomic::{AtomicU16, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use ambilight_core::calibration::{
    bypass_brightness_gamma, calib_stream_flags, corner_frame, count_step_frame, pad_strip,
    single_led_frame, strip_len_for_preview,
};
use ambilight_core::detector::ScreenProfile;
use ambilight_core::device::DeviceRecord;
use ambilight_core::profile::apply_profile_rgb;
use ambilight_core::stream::{
    encode_transport_mode, fragment_rgb, uses_v21_protocol, uses_v22_protocol, FLAG_FAST,
    FLAG_RAW_LOW_LATENCY, FLAG_SOFT, FLAG_STATIC_HOLD, KEYFRAME_MS, MAX_UDP_PAYLOAD,
};
use ambilight_core::music::{map_music_leds, MusicProfile};
use ambilight_desktop::{audio_snapshot, sample_lut_cropped, FrameRgb};

use crate::runtime::Engine;
use crate::usb;

static SEQ: AtomicU16 = AtomicU16::new(1);
static TX_BYTES: AtomicU64 = AtomicU64::new(0);
static TX_PACKETS: AtomicU32 = AtomicU32::new(0);
static TX_WINDOW_MS: AtomicU64 = AtomicU64::new(0);
static TX_FPS: AtomicU32 = AtomicU32::new(0);
static TX_FRAMES: AtomicU32 = AtomicU32::new(0);
static TX_FRAME_WINDOW_MS: AtomicU64 = AtomicU64::new(0);
static TX_FRAME_FPS: AtomicU32 = AtomicU32::new(0);
static LAST_PACKET: AtomicU32 = AtomicU32::new(0);
static FRAME_BYTES_SUM: AtomicU64 = AtomicU64::new(0);
static FRAME_BYTES_N: AtomicU32 = AtomicU32::new(0);
static FORCE_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_compat_encoding(on: bool) {
    FORCE_FULL.store(on, Ordering::Relaxed);
}

fn force_full() -> bool {
    FORCE_FULL.load(Ordering::Relaxed)
}
static DELTA_HITS: AtomicU32 = AtomicU32::new(0);
static DELTA_TOTAL: AtomicU32 = AtomicU32::new(0);

struct TxPrev {
    rgb: Vec<u8>,
    last_key_ms: u64,
}

fn prev_map() -> &'static Mutex<HashMap<String, TxPrev>> {
    static MAP: OnceLock<Mutex<HashMap<String, TxPrev>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn note_tx(packet_len: usize) {
    TX_BYTES.fetch_add(packet_len as u64, Ordering::Relaxed);
    TX_PACKETS.fetch_add(1, Ordering::Relaxed);
    LAST_PACKET.store(packet_len as u32, Ordering::Relaxed);
    FRAME_BYTES_SUM.fetch_add(packet_len as u64, Ordering::Relaxed);
    FRAME_BYTES_N.fetch_add(1, Ordering::Relaxed);
    let now = crate::runtime::now_ms();
    let start = TX_WINDOW_MS.load(Ordering::Relaxed);
    if start == 0 {
        TX_WINDOW_MS.store(now, Ordering::Relaxed);
    } else if now.saturating_sub(start) >= 1000 {
        TX_FPS.store(TX_PACKETS.swap(0, Ordering::Relaxed), Ordering::Relaxed);
        TX_WINDOW_MS.store(now, Ordering::Relaxed);
    }
}

pub fn note_tx_frame() {
    let now = crate::runtime::now_ms();
    let start = TX_FRAME_WINDOW_MS.load(Ordering::Relaxed);
    TX_FRAMES.fetch_add(1, Ordering::Relaxed);
    if start == 0 {
        TX_FRAME_WINDOW_MS.store(now, Ordering::Relaxed);
    } else if now.saturating_sub(start) >= 1000 {
        TX_FRAME_FPS.store(TX_FRAMES.swap(0, Ordering::Relaxed), Ordering::Relaxed);
        TX_FRAME_WINDOW_MS.store(now, Ordering::Relaxed);
    }
}

pub fn measured_tx_fps() -> u32 {
    TX_FRAME_FPS.load(Ordering::Relaxed)
}

pub fn frame_bytes_avg() -> u32 {
    let n = FRAME_BYTES_N.load(Ordering::Relaxed).max(1) as u64;
    (FRAME_BYTES_SUM.load(Ordering::Relaxed) / n) as u32
}

pub fn transport_metrics() -> serde_json::Value {
    let bytes = TX_BYTES.load(Ordering::Relaxed);
    let packets = TX_PACKETS.load(Ordering::Relaxed).max(1) as u64;
    let total = DELTA_TOTAL.load(Ordering::Relaxed).max(1);
    serde_json::json!({
        "kbps": (bytes * 8) / 1000,
        "avg_packet_bytes": LAST_PACKET.load(Ordering::Relaxed),
        "tx_fps": measured_tx_fps(),
        "tx_packet_fps": TX_FPS.load(Ordering::Relaxed),
        "delta_ratio": DELTA_HITS.load(Ordering::Relaxed) as f32 / total as f32,
        "avg_window_packets": packets,
    })
}

pub fn encode_or_fragment(
    device_id: &str,
    seq: u16,
    flags: u8,
    rgb: &[[u8; 3]],
    fw: &str,
    usb: bool,
    force_full: bool,
) -> Vec<Vec<u8>> {
    if !uses_v22_protocol(fw) {
        return fragment_rgb(seq, flags, rgb);
    }
    let now = crate::runtime::now_ms();
    let mut map = prev_map().lock().unwrap_or_else(|e| e.into_inner());
    let entry = map.entry(device_id.to_string()).or_insert(TxPrev {
        rgb: Vec::new(),
        last_key_ms: 0,
    });
    let keyframe = entry.rgb.is_empty() || now.saturating_sub(entry.last_key_ms) >= KEYFRAME_MS;
    let allow_half = usb
        && flags & FLAG_RAW_LOW_LATENCY == 0
        && flags & ambilight_core::FLAG_CALIB_SINGLE == 0
        && !force_full;
    let packet = encode_transport_mode(
        seq,
        flags,
        rgb,
        &entry.rgb,
        keyframe,
        allow_half || !usb,
        force_full,
    );
    DELTA_TOTAL.fetch_add(1, Ordering::Relaxed);
    if packet.len() > 14 && packet[3] & ambilight_core::FLAG_DELTA_RLE != 0 {
        DELTA_HITS.fetch_add(1, Ordering::Relaxed);
    }
    if keyframe || packet[3] & ambilight_core::FLAG_FULL != 0 {
        entry.last_key_ms = now;
    }
    entry.rgb = rgb.iter().flat_map(|p| p.iter().copied()).collect();
    if packet.len() <= MAX_UDP_PAYLOAD || usb {
        vec![packet]
    } else {
        fragment_rgb(seq, flags | ambilight_core::FLAG_FULL, rgb)
            .into_iter()
            .filter(|p| p.len() <= MAX_UDP_PAYLOAD)
            .collect()
    }
}

fn scale_bri(rgb: &[[u8; 3]], bri: u8) -> Vec<[u8; 3]> {
    rgb.iter()
        .map(|p| {
            [
                ((p[0] as u16 * bri as u16) / 100) as u8,
                ((p[1] as u16 * bri as u16) / 100) as u8,
                ((p[2] as u16 * bri as u16) / 100) as u8,
            ]
        })
        .collect()
}

fn stream_flags(ui_mode: &str, scene: &str, static_hold: bool) -> u8 {
    let mut flags = 0u8;
    if ui_mode == "light" || static_hold {
        flags |= FLAG_STATIC_HOLD;
    }
    if ui_mode == "music" || scene == "gaming" {
        flags |= FLAG_FAST | FLAG_RAW_LOW_LATENCY;
    } else if scene == "cinema" || scene == "movie" {
        flags |= FLAG_SOFT;
    }
    flags
}

fn udp() -> &'static UdpSocket {
    static SOCK: OnceLock<UdpSocket> = OnceLock::new();
    SOCK.get_or_init(|| {
        let sock = UdpSocket::bind("0.0.0.0:0").expect("udp output bind");
        let _ = sock.set_broadcast(true);
        sock
    })
}

fn led_count(rec: &DeviceRecord) -> u16 {
    if rec.led_count >= 1 && rec.led_count <= 1000 {
        rec.led_count
    } else {
        60
    }
}

fn solid(count: u16, color: [u8; 3]) -> Vec<[u8; 3]> {
    vec![color; count as usize]
}

fn average_frame(frame: &FrameRgb) -> [u8; 3] {
    if frame.rgb.len() < 3 {
        return [8, 6, 4];
    }
    let mut r = 0u64;
    let mut g = 0u64;
    let mut b = 0u64;
    let mut n = 0u64;
    let step = ((frame.rgb.len() / 3) / 64).max(1) * 3;
    let mut i = 0;
    while i + 2 < frame.rgb.len() {
        r += frame.rgb[i] as u64;
        g += frame.rgb[i + 1] as u64;
        b += frame.rgb[i + 2] as u64;
        n += 1;
        i += step;
    }
    if n == 0 {
        [8, 6, 4]
    } else {
        [(r / n) as u8, (g / n) as u8, (b / n) as u8]
    }
}

fn fit_count(mut rgb: Vec<[u8; 3]>, count: u16) -> Vec<[u8; 3]> {
    let n = count as usize;
    if rgb.len() > n {
        rgb.truncate(n);
    } else if rgb.len() < n {
        let fill = rgb.last().copied().unwrap_or([0, 0, 0]);
        rgb.resize(n, fill);
    }
    rgb
}

fn send_v2_udp(ip: &str, rec: &DeviceRecord, rgb: &[[u8; 3]], flags: u8) {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    if uses_v21_protocol(&rec.fw) {
        for datagram in encode_or_fragment(&rec.id.0, seq, flags, rgb, &rec.fw, false, force_full()) {
            note_tx(datagram.len());
            let _ = udp().send_to(&datagram, format!("{ip}:4048"));
        }
        note_tx_frame();
        return;
    }
    let count = rgb.len().min(498) as u16;
    let mut frame = Vec::with_capacity(6 + count as usize * 3);
    frame.extend_from_slice(b"AL");
    frame.extend_from_slice(&seq.to_be_bytes());
    frame.extend_from_slice(&count.to_be_bytes());
    for px in rgb.iter().take(count as usize) {
        frame.extend_from_slice(px);
    }
    note_tx(frame.len());
    note_tx_frame();
    let _ = udp().send_to(&frame, format!("{ip}:4048"));
}

fn send_legacy_udp(ip: &str, bri: u8, rgb: &[[u8; 3]]) {
    let count = rgb.len().min(499);
    let mut frame = Vec::with_capacity(2 + count * 3);
    frame.push(0x02);
    frame.push(bri);
    for px in rgb.iter().take(count) {
        frame.extend_from_slice(px);
    }
    let _ = udp().send_to(&frame, format!("{ip}:4210"));
}

fn send_usb(path: &str, rec: &DeviceRecord, rgb: &[[u8; 3]], flags: u8) -> bool {
    usb::send_usb_stream(path, rec, rgb, flags).is_ok()
}

fn lut_rect_count(lut: &ambilight_core::mapping::SamplingLut) -> u32 {
    lut.leds.iter().filter(|l| l.rect.is_some()).count() as u32
}

fn sample_is_fallback(rgb: &[[u8; 3]]) -> bool {
    !rgb.is_empty() && rgb.iter().all(|p| *p == [8, 6, 4])
}

pub async fn push_lights(engine: &Engine) {
    if engine.sim {
        return;
    }
    if engine.preview.lock().await.active {
        engine.pipe.lock().await.last_drop_reason = "preview_active".into();
        return;
    }
    if !engine.stream_allowed().await {
        engine.pipe.lock().await.last_drop_reason = "wizard_block".into();
        return;
    }
    let power = *engine.power.lock().await;
    let bri = (*engine.brightness.lock().await).min(100);
    let mut ui_mode = engine.ui_mode.lock().await.clone();
    if ui_mode == "pc" {
        ui_mode = "screen".into();
    }
    let scene = engine.scene.lock().await.clone();
    let color = *engine.color.lock().await;
    let devices = engine.registry.lock().await.list();
    let luts = engine.luts.lock().await.clone();
    let fallback_lut = engine.lut.lock().await.clone();
    let profile = match scene.as_str() {
        "gaming" => ScreenProfile::Gaming,
        "cinema" | "movie" => ScreenProfile::Cinema,
        _ => ScreenProfile::Neutral,
    };
    let frames = engine.last_frames.lock().await.clone();
    let cfg = crate::config::load();
    let encoding = if cfg.stream_encoding == "compat" {
        "compat".to_string()
    } else {
        engine.stream_encoding.lock().await.clone()
    };
    set_compat_encoding(encoding == "compat");
    let music_energy = (*engine.music_energy.lock().await).min(100);
    let music_profile = MusicProfile::parse(&engine.music_profile.lock().await);

    let now = crate::runtime::now_ms();
    let last_ms = *engine.last_send_rgb_ms.lock().await;
    let dt = now.saturating_sub(last_ms).min(80) as u32;
    *engine.last_send_rgb_ms.lock().await = now;

    if devices.is_empty() {
        engine.pipe.lock().await.last_drop_reason = "no_target".into();
        return;
    }

    let mut sent_any = false;
    let mut last_sample = [0u8; 3];
    let mut rects = 0u32;
    let mut transport = String::new();
    let mut target = String::new();
    let selected = engine.selected_id.lock().await.clone();

    for rec in &devices {
        let count = led_count(rec);
        if !power {
            dispatch(
                &rec,
                0,
                &solid(count, [0, 0, 0]),
                FLAG_STATIC_HOLD,
            );
            sent_any = true;
            continue;
        }
        let lut = luts
            .get(&rec.id.0)
            .or_else(|| {
                rec.legacy_id
                    .as_ref()
                    .and_then(|id| luts.get(id))
            })
            .unwrap_or(&fallback_lut);
        rects = rects.max(lut_rect_count(lut));

        let rgb = if ui_mode == "light" {
            solid(count, color)
        } else if ui_mode == "music" {
            map_music_leds(count, audio_snapshot(), music_energy, music_profile)
        } else {
            if lut_rect_count(lut) == 0 {
                engine.pipe.lock().await.last_drop_reason = "empty_lut".into();
                continue;
            }
            if frames.is_empty() {
                continue;
            }
            let sampled = sample_lut_cropped(lut, &frames, None);
            if sampled.is_empty() || sample_is_fallback(&sampled) {
                engine.pipe.lock().await.last_drop_reason = "empty_lut".into();
                continue;
            }
            last_sample = sampled[sampled.len() / 2];
            let prev = engine.last_rgb.lock().await.clone();
            let processed = apply_profile_rgb(profile, sampled, &prev, dt.max(1));
            fit_count(processed, count)
        };

        let unchanged = ui_mode != "light"
            && ui_mode != "music"
            && rgb == *engine.last_rgb.lock().await;
        if unchanged && now.saturating_sub(last_ms) < 1000 {
            engine.pipe.lock().await.last_drop_reason = "unchanged_hold".into();
            continue;
        }
        // Live Screen/Music must not raise STATIC_HOLD just because a previous empty LUT froze.
        let hold = ui_mode == "light" || (unchanged && ui_mode != "screen" && ui_mode != "music");
        let flags = stream_flags(&ui_mode, &scene, hold);
        if ui_mode != "music" && !rgb.is_empty() {
            *engine.last_rgb.lock().await = rgb.clone();
        }
        let scaled = if rec.v2 { scale_bri(&rgb, bri) } else { rgb };
        let path = dispatch(rec, bri, &scaled, flags);
        if !path.is_empty() {
            sent_any = true;
            if selected.as_deref() == Some(rec.id.0.as_str()) || target.is_empty() {
                target = rec.id.0.clone();
                transport = path.to_string();
            }
        }
    }

    let mut pipe = engine.pipe.lock().await;
    pipe.lut_rect_count = rects;
    if last_sample != [0, 0, 0] {
        pipe.last_rgb_sample = last_sample;
    }
    if !target.is_empty() {
        pipe.target_device_id = target;
        pipe.active_transport = transport;
    }
    pipe.frame_bytes_avg = frame_bytes_avg();
    if sent_any {
        pipe.accepted_frames = pipe.accepted_frames.saturating_add(1);
        if pipe.last_drop_reason == "unchanged_hold" || pipe.last_drop_reason == "empty_lut" {
            pipe.last_drop_reason = "none".into();
        }
    } else if pipe.last_drop_reason.is_empty() {
        pipe.last_drop_reason = "no_target".into();
    }
}

pub async fn push_blackout(engine: &Engine) {
    if engine.sim {
        return;
    }
    let devices = engine.registry.lock().await.list();
    for rec in devices {
        dispatch(
            &rec,
            0,
            &solid(led_count(&rec), [0, 0, 0]),
            FLAG_STATIC_HOLD,
        );
    }
}

fn led_index_at(t: f32, count: u16) -> usize {
    if count < 1 {
        return 0;
    }
    let clamped = t.clamp(0.0, 1.0);
    let n = ((clamped * (count as f32 - 1.0)).round() as i32 + 1).clamp(1, count as i32);
    (n - 1) as usize
}

fn preview_rgb(preview: &crate::runtime::PreviewState, strip_len: u16) -> Vec<[u8; 3]> {
    let count = preview.count.clamp(1, 1000);
    if preview.mode == "count" {
        return count_step_frame(strip_len, count);
    }
    let pin = led_index_at(preview.pin, count) as u16;
    if preview.mode == "corner" {
        return corner_frame(strip_len, pin, preview.wrap);
    }
    if preview.mode == "single" {
        return single_led_frame(strip_len, pin, [255, 255, 255]);
    }
    if preview.chase_on {
        let mut rgb = vec![[0u8, 0, 0]; strip_len as usize];
        let center = led_index_at(preview.chase, count) as i32;
        let n = count as i32;
        for d in -4i32..=4 {
            let mut idx = center + d;
            if preview.wrap {
                idx = ((idx % n) + n) % n;
            } else if idx < 0 || idx >= n {
                continue;
            }
            if (idx as usize) < rgb.len() {
                rgb[idx as usize] = match d.abs() {
                    0 => [200, 150, 70],
                    1 => [120, 80, 30],
                    2 => [60, 36, 12],
                    3 => [24, 14, 6],
                    _ => [10, 6, 2],
                };
            }
        }
        return pad_strip(rgb, strip_len);
    }
    single_led_frame(strip_len, pin, [255, 255, 255])
}

pub async fn push_preview(engine: &Engine) {
    if engine.sim {
        return;
    }
    if !*engine.power.lock().await {
        return;
    }
    let preview = engine.preview.lock().await.clone();
    if !preview.active || preview.count < 1 {
        return;
    }
    let rec = {
        let devices = engine.registry.lock().await.list();
        devices.into_iter().find(|d| {
            d.id.0 == preview.device_id
                || d.legacy_id.as_deref() == Some(preview.device_id.as_str())
        })
    };
    let Some(rec) = rec else {
        return;
    };
    let strip_len = strip_len_for_preview(preview.count, led_count(&rec));
    let rgb = bypass_brightness_gamma(&preview_rgb(&preview, strip_len));
    dispatch(&rec, 100, &rgb, calib_stream_flags(&rec.fw));
}

/// Hold one LED at full brightness until the index changes or the wizard ends.
pub async fn calibration_single_led(engine: &Engine, device_id: &str, index: u16, color: [u8; 3]) {
    engine
        .set_preview(crate::runtime::PreviewState {
            active: true,
            device_id: device_id.to_string(),
            mode: "single".into(),
            count: engine
                .registry
                .lock()
                .await
                .get(device_id)
                .map(|r| r.led_count.max(index.saturating_add(1)))
                .unwrap_or(index.saturating_add(1).max(1)),
            pin: {
                let count = engine
                    .registry
                    .lock()
                    .await
                    .get(device_id)
                    .map(|r| r.led_count.max(1))
                    .unwrap_or(1);
                if count <= 1 {
                    0.0
                } else {
                    index as f32 / (count - 1) as f32
                }
            },
            chase: 0.0,
            chase_on: false,
            wrap: false,
        })
        .await;
    let _ = color;
    push_preview(engine).await;
}

fn dispatch(rec: &DeviceRecord, bri: u8, rgb: &[[u8; 3]], flags: u8) -> &'static str {
    if rec.v2 {
        if let Some(path) = rec.usb_path.as_deref().filter(|s| !s.is_empty()) {
            if send_usb(path, rec, rgb, flags) {
                return "usb";
            }
        }
        if let Some(ip) = rec.ip.as_deref().filter(|s| !s.is_empty()) {
            send_v2_udp(ip, rec, rgb, flags);
            return "wifi";
        }
        return "";
    }
    if let Some(ip) = rec.ip.as_deref().filter(|s| !s.is_empty()) {
        send_legacy_udp(ip, bri, rgb);
        note_tx_frame();
        return "wifi";
    }
    ""
}

pub async fn apply_power(engine: &Engine, on: bool) {
    let devices = engine.registry.lock().await.list();
    for rec in devices {
        if !on {
            dispatch(
                &rec,
                0,
                &solid(led_count(&rec), [0, 0, 0]),
                FLAG_STATIC_HOLD,
            );
        }
        let op = if on { "on" } else { "off" };
        if rec.v2 {
            for _ in 0..3 {
                if crate::lamp::send_lamp_op(&rec, serde_json::json!({"op": op})).await {
                    break;
                }
            }
        } else if !on {
            dispatch(&rec, 0, &solid(led_count(&rec), [0, 0, 0]), FLAG_STATIC_HOLD);
        }
    }
}

pub async fn apply_brightness(engine: &Engine, bri: u8) {
    let devices = engine.registry.lock().await.list();
    for rec in devices {
        if rec.v2 {
            let _ = crate::lamp::send_lamp_op(&rec, serde_json::json!({"op": "bri", "v": bri})).await;
        }
    }
}

pub async fn apply_color(engine: &Engine, rgb: [u8; 3]) {
    let devices = engine.registry.lock().await.list();
    for rec in devices {
        if rec.v2 {
            let _ = crate::lamp::send_lamp_op(
                &rec,
                serde_json::json!({"op": "color", "r": rgb[0], "g": rgb[1], "b": rgb[2]}),
            )
            .await;
        }
    }
}
