use std::collections::HashMap;
use std::io::Write;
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
/// After a successful USB frame, ignore Wi-Fi fallback for this long.
pub const USB_GATE_MS: u64 = 1000;
static LAST_USB_OK_MS: AtomicU64 = AtomicU64::new(0);
static TX_FRAME_FPS: AtomicU32 = AtomicU32::new(0);
static LAST_PACKET: AtomicU32 = AtomicU32::new(0);
static FRAME_BYTES_SUM: AtomicU64 = AtomicU64::new(0);
static FRAME_BYTES_N: AtomicU32 = AtomicU32::new(0);
static FORCE_FULL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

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

/// Screen keepalive interval. Must stay well below firmware hold (5000 ms).
pub const KEEPALIVE_MS: u64 = 150;
pub const HW_STATIC_TEST_MS: u64 = 60_000;
pub const HW_STATIC_TEST_COLOR: [u8; 3] = [32, 200, 96];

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
    if engine.ha.handoff.lock().await.sleeping() {
        engine.pipe.lock().await.last_drop_reason = "sleep_hold".into();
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
        "desktop" | "neutral" => ScreenProfile::Neutral,
        _ => ScreenProfile::Neutral,
    };
    let frames = engine.last_frames.lock().await.clone();
    set_compat_encoding(true);
    let music_energy = (*engine.music_energy.lock().await).min(100);
    let music_profile = MusicProfile::parse(&engine.music_profile.lock().await);

    let now = crate::runtime::now_ms();
    let last_ms = *engine.last_send_rgb_ms.lock().await;
    let last_tx = *engine.last_tx_ms.lock().await;
    let dt = now.saturating_sub(last_ms).min(80) as u32;
    *engine.last_send_rgb_ms.lock().await = now;
    let keepalive_due = last_tx == 0 || now.saturating_sub(last_tx) >= KEEPALIVE_MS;
    let prev_rgb = engine.last_rgb.lock().await.clone();
    let frames_hash = hash_frames(&frames);
    let letterbox = {
        let lb = engine.letterbox.lock().await;
        (lb.top, lb.bottom, lb.left, lb.right)
    };
    let backend = engine.capture_backend.lock().await.to_string();
    let debug_on = crate::config::load().debug_color_log;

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
    let map_started = std::time::Instant::now();
    let mut send_ms = 0f32;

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
                if prev_rgb.is_empty() || !keepalive_due {
                    continue;
                }
                fit_count(prev_rgb.clone(), count)
            } else {
                let sampled = sample_lut_cropped(lut, &frames, None);
                if sampled.is_empty() || sample_is_fallback(&sampled) {
                    if prev_rgb.is_empty() || !keepalive_due {
                        engine.pipe.lock().await.last_drop_reason = "empty_lut".into();
                        continue;
                    }
                    fit_count(prev_rgb.clone(), count)
                } else {
                    last_sample = sampled[sampled.len() / 2];
                    let processed = apply_profile_rgb(profile, sampled, &prev_rgb, dt.max(1));
                    fit_count(processed, count)
                }
            }
        };

        let unchanged = ui_mode != "light"
            && ui_mode != "music"
            && rgb == prev_rgb;
        if unchanged && !keepalive_due {
            engine.pipe.lock().await.last_drop_reason = "unchanged_hold".into();
            continue;
        }
        // Unchanged Screen keepalives raise STATIC_HOLD so firmware copies the last colors.
        let hold = ui_mode == "light" || unchanged;
        let flags = stream_flags(&ui_mode, &scene, hold);
        if ui_mode != "music" && !rgb.is_empty() {
            *engine.last_rgb.lock().await = rgb.clone();
        }
        let scaled = if rec.v2 { scale_bri(&rgb, bri) } else { rgb };
        let send_started = std::time::Instant::now();
        let path = dispatch(rec, bri, &scaled, flags);
        send_ms += send_started.elapsed().as_secs_f32() * 1000.0;
        if !path.is_empty() {
            sent_any = true;
            if selected.as_deref() == Some(rec.id.0.as_str()) || target.is_empty() {
                target = rec.id.0.clone();
                transport = path.to_string();
            }
        }
    }

    let mut pipe = engine.pipe.lock().await;
    pipe.map_ms = (map_started.elapsed().as_secs_f32() * 1000.0 - send_ms).max(0.0);
    pipe.send_ms = send_ms;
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
        drop(pipe);
        *engine.last_tx_ms.lock().await = now;
        if debug_on && ui_mode == "screen" && last_sample != [0, 0, 0] {
            maybe_log_color_jump(
                engine,
                last_sample,
                frames_hash,
                &scene,
                letterbox,
                &backend,
            )
            .await;
            let transport_now = engine.pipe.lock().await.active_transport.clone();
            let mut watch = engine.color_watch.lock().await;
            watch.frame_hash = frames_hash;
            watch.scene = scene;
            watch.letterbox = letterbox;
            watch.backend = backend;
            watch.transport = transport_now;
            watch.sample = last_sample;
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

async fn send_lamp_op_retry(rec: &DeviceRecord, op: serde_json::Value) -> bool {
    if !rec.v2 {
        return false;
    }
    for _ in 0..3 {
        if crate::lamp::send_lamp_op(rec, op.clone()).await {
            return true;
        }
    }
    false
}

async fn force_lamp_off(engine: &Engine) {
    push_blackout(engine).await;
    let devices = engine.registry.lock().await.list();
    for rec in devices {
        if rec.v2 {
            let _ = send_lamp_op_retry(&rec, serde_json::json!({"op": "bri", "v": 0})).await;
            let _ = send_lamp_op_retry(&rec, serde_json::json!({"op": "off"})).await;
        } else {
            dispatch(&rec, 0, &solid(led_count(&rec), [0, 0, 0]), FLAG_STATIC_HOLD);
        }
    }
    *engine.last_rgb.lock().await = Vec::new();
}

/// Stop Ambilight and put the lamp into the last HA state, or fully OFF.
pub async fn push_sleep_handoff(engine: &Engine) {
    if engine.sim {
        return;
    }
    let restore = engine.ha.handoff.lock().await.sleep_restore_state();
    if !restore.power || restore.bri == 0 {
        force_lamp_off(engine).await;
        return;
    }
    let devices = engine.registry.lock().await.list();
    if devices.is_empty() {
        force_lamp_off(engine).await;
        return;
    }
    let mut restored_any = false;
    for rec in &devices {
        if rec.v2 {
            let rgb = solid(
                led_count(rec),
                [
                    ((restore.r as u16 * restore.bri as u16) / 100) as u8,
                    ((restore.g as u16 * restore.bri as u16) / 100) as u8,
                    ((restore.b as u16 * restore.bri as u16) / 100) as u8,
                ],
            );
            dispatch(rec, restore.bri, &rgb, FLAG_STATIC_HOLD);
            let bri_ok =
                send_lamp_op_retry(rec, serde_json::json!({"op": "bri", "v": restore.bri})).await;
            let color_ok = send_lamp_op_retry(
                rec,
                serde_json::json!({"op": "color", "r": restore.r, "g": restore.g, "b": restore.b}),
            )
            .await;
            let on_ok = send_lamp_op_retry(rec, serde_json::json!({"op": "on"})).await;
            if bri_ok && color_ok && on_ok {
                restored_any = true;
                continue;
            }
        } else {
            let rgb = solid(
                led_count(rec),
                [
                    ((restore.r as u16 * restore.bri as u16) / 100) as u8,
                    ((restore.g as u16 * restore.bri as u16) / 100) as u8,
                    ((restore.b as u16 * restore.bri as u16) / 100) as u8,
                ],
            );
            if !dispatch(rec, restore.bri, &rgb, FLAG_STATIC_HOLD).is_empty() {
                restored_any = true;
                continue;
            }
        }
        dispatch(
            rec,
            0,
            &solid(led_count(rec), [0, 0, 0]),
            FLAG_STATIC_HOLD,
        );
        if rec.v2 {
            let _ = send_lamp_op_retry(rec, serde_json::json!({"op": "off"})).await;
        }
    }
    if !restored_any {
        force_lamp_off(engine).await;
        return;
    }
    *engine.last_rgb.lock().await = Vec::new();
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
                LAST_USB_OK_MS.store(crate::runtime::now_ms(), Ordering::Relaxed);
                return "usb";
            }
            let last_usb = LAST_USB_OK_MS.load(Ordering::Relaxed);
            let now = crate::runtime::now_ms();
            if last_usb != 0 && now.saturating_sub(last_usb) < USB_GATE_MS {
                return "";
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

fn hash_frames(frames: &[(String, FrameRgb)]) -> u64 {
    let mut h = 1469598103934665603u64;
    for (id, frame) in frames {
        for b in id.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(1099511628211);
        }
        h ^= frame.w as u64;
        h = h.wrapping_mul(1099511628211);
        h ^= frame.h as u64;
        let src = if frame.rgb.len() >= 3 {
            frame.rgb.as_slice()
        } else {
            frame.bgra.as_slice()
        };
        if src.is_empty() {
            continue;
        }
        let step = (src.len() / 1024).max(1);
        let mut i = 0;
        while i < src.len() {
            h ^= src[i] as u64;
            h = h.wrapping_mul(1099511628211);
            i += step;
        }
    }
    h
}

fn sample_delta(a: [u8; 3], b: [u8; 3]) -> u8 {
    a[0].abs_diff(b[0]).max(a[1].abs_diff(b[1])).max(a[2].abs_diff(b[2]))
}

async fn maybe_log_color_jump(
    engine: &Engine,
    sample: [u8; 3],
    frames_hash: u64,
    scene: &str,
    letterbox: (u32, u32, u32, u32),
    backend: &str,
) {
    let watch = engine.color_watch.lock().await.clone();
    if watch.sample == [0, 0, 0] {
        return;
    }
    if sample_delta(watch.sample, sample) < 16 {
        return;
    }
    let transport = engine.pipe.lock().await.active_transport.clone();
    let lamp = engine.lamp_stats.lock().await.clone();
    let rx_fps = lamp.get("rx_fps").and_then(|v| v.as_u64());
    let lamp_mode = lamp.get("mode").and_then(|v| v.as_u64());
    let source = if !watch.scene.is_empty() && watch.scene != scene {
        "AUTO_SWITCH"
    } else if watch.letterbox != (0, 0, 0, 0) && watch.letterbox != letterbox {
        "LETTERBOX_OFFSET"
    } else if !watch.backend.is_empty()
        && watch.backend != backend
        && (backend.contains("gdi")
            || backend.contains("wgc")
            || backend.contains("fallback")
            || watch.backend.contains("dxgi"))
    {
        "DXGI_FALLBACK"
    } else if !watch.transport.is_empty() && !transport.is_empty() && watch.transport != transport {
        "USB_WIFI_SWITCH"
    } else if rx_fps == Some(0) || lamp_mode == Some(3) {
        "FW_TIMEOUT"
    } else {
        "FRAME_DELTA"
    };
    let line = format!(
        "color_jump source={source} sample={:?}->{:?} hash={:#x}->{:#x} scene={}->{} letterbox={:?}->{:?} backend={}->{} transport={}->{} rx_fps={rx_fps:?}",
        watch.sample,
        sample,
        watch.frame_hash,
        frames_hash,
        watch.scene,
        scene,
        watch.letterbox,
        letterbox,
        watch.backend,
        backend,
        watch.transport,
        transport
    );
    tracing::info!("{line}");
    if let Ok(mut file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(crate::config::log_path())
    {
        let _ = writeln!(file, "{line}");
    }
}

/// Send one fixed color with STATIC_HOLD, bypassing capture, for the hardware sanity test.
pub async fn push_hw_static_test(engine: &Engine) {
    if engine.sim {
        return;
    }
    let now = crate::runtime::now_ms();
    let until = *engine.hw_static_until_ms.lock().await;
    if until == 0 {
        return;
    }
    if now >= until {
        *engine.hw_static_until_ms.lock().await = 0;
        return;
    }
    let bri = (*engine.brightness.lock().await).min(100);
    let devices = engine.registry.lock().await.list();
    if devices.is_empty() {
        engine.pipe.lock().await.last_drop_reason = "no_target".into();
        return;
    }
    let mut sent_any = false;
    let mut transport = String::new();
    let mut target = String::new();
    let selected = engine.selected_id.lock().await.clone();
    for rec in &devices {
        let count = led_count(rec);
        let rgb = solid(count, HW_STATIC_TEST_COLOR);
        let scaled = if rec.v2 { scale_bri(&rgb, bri) } else { rgb };
        let path = dispatch(rec, bri, &scaled, FLAG_STATIC_HOLD);
        if !path.is_empty() {
            sent_any = true;
            if selected.as_deref() == Some(rec.id.0.as_str()) || target.is_empty() {
                target = rec.id.0.clone();
                transport = path.to_string();
            }
        }
    }
    if sent_any {
        *engine.last_tx_ms.lock().await = now;
        let mut pipe = engine.pipe.lock().await;
        pipe.accepted_frames = pipe.accepted_frames.saturating_add(1);
        pipe.last_drop_reason = "hw_static_test".into();
        if !target.is_empty() {
            pipe.target_device_id = target;
            pipe.active_transport = transport;
        }
    }
}

pub async fn start_hw_static_test(engine: &Engine) -> Result<u64, String> {
    if engine.registry.lock().await.list().is_empty() {
        return Err("no_target".into());
    }
    let until = crate::runtime::now_ms().saturating_add(HW_STATIC_TEST_MS);
    *engine.hw_static_until_ms.lock().await = until;
    push_hw_static_test(engine).await;
    Ok(until)
}
