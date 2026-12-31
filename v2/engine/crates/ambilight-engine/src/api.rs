use std::sync::Arc;

use ambilight_core::detector::ActivityMode;
use ambilight_core::governor::GovernorMode;
use ambilight_core::legacy::legacy_ota_fits;
use ambilight_desktop::{
    apply_overlay, list_monitors, overlay_status, sample_process, OverlayRequest,
};
use ambilight_desktop::overlay::OverlayMonitorState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tower_http::cors::CorsLayer;

use crate::config::{self, AppConfig};
use crate::runtime::Engine;

pub fn router(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/api/health", get(health))
        .route("/api/status", get(status))
        .route("/api/devices", get(devices))
        .route("/api/devices/scan", post(scan_devices))
        .route("/api/devices/add", post(add_device))
        .route("/api/monitors", get(monitors))
        .route("/api/power", post(power))
        .route("/api/brightness", post(brightness))
        .route("/api/legacy/ota-plan", post(ota_plan))
        .route("/api/legacy/ota-info", get(ota_info))
        .route("/api/legacy/ota", post(legacy_ota))
        .route("/api/legacy/ota-status", get(ota_status))
        .route("/api/ha", get(ha_status))
        .route("/api/ha/config", get(ha_config).post(set_ha_config))
        .route("/api/ha/test", post(test_ha))
        .route("/api/config", get(get_config).post(set_config))
        .route("/api/override", post(set_override))
        .route("/api/wizard", post(set_wizard))
        .route("/api/mode", post(set_mode))
        .route("/api/scene", post(set_scene))
        .route("/api/music-energy", post(set_music_energy))
        .route("/api/music-profile", post(set_music_profile))
        .route("/api/light-profile", post(set_light_profile))
        .route("/api/color", post(set_color))
        .route("/api/select", post(select_device))
        .route("/api/performance", post(set_performance))
        .route("/api/reconnect", post(reconnect))
        .route("/api/layout", get(layout).post(set_layout))
        .route("/api/chase", post(chase))
        .route("/api/wizard/preview", post(wizard_preview))
        .route("/api/devices/led-count", post(set_led_count))
        .route("/api/devices/setup", post(save_device_setup))
        .route("/api/devices/rename", post(rename_device))
        .route("/api/devices/identify", post(identify_device))
        .route("/api/devices/calibrate", post(calibrate_device))
        .route("/api/devices/remove", post(remove_device))
        .route("/api/scan-margins", get(get_scan_margins).post(set_scan_margins))
        .route("/api/scan-margins/reset", post(reset_scan_margins))
        .route("/api/scan-preview", get(scan_preview))
        .route("/api/scan-lut", get(scan_lut))
        .route("/api/capture/pause", post(set_capture_pause))
        .route("/api/overlay", get(get_overlay).post(set_overlay))
        .route("/api/hw/static-test", post(hw_static_test))
        .layer(CorsLayer::permissive())
        .with_state(engine)
}

async fn health() -> Json<Value> {
    Json(json!({"ok": true, "gen": "v2"}))
}

fn device_id_str(id: &ambilight_core::protocol::DeviceId) -> String {
    id.0.clone()
}

async fn status(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let proc = sample_process();
    let devices = engine.registry.lock().await.list();
    let mode = engine.detector.lock().await.current();
    let auto_paused = *engine.auto_user_paused.lock().await || !engine.auto_allowed().await;
    let owner = engine.active_owner().await;
    let epoch = engine.state_epoch.load(std::sync::atomic::Ordering::SeqCst);
    let gov = engine.governor.lock().await;
    let gov_mode = gov.mode();
    let hz = gov.target_hz();
    drop(gov);
    let selected = engine.selected_id.lock().await.clone();
    let primary = selected
        .as_ref()
        .and_then(|id| devices.iter().find(|d| device_id_str(&d.id) == *id))
        .or_else(|| devices.first());
    let ui_mode = engine.ui_mode.lock().await.clone();
    let scene = engine.scene.lock().await.clone();
    let color = *engine.color.lock().await;
    let kelvin = *engine.kelvin.lock().await;
    let cap = config::load().brightness_cap.min(100);
    let bri = (*engine.brightness.lock().await).min(cap);
    let lamp = engine.lamp_stats.lock().await.clone();
    let pipe = engine.pipe.lock().await.clone();
    let mut body = json!({
        "power": *engine.power.lock().await,
        "brightness": bri,
        "devices": devices.len(),
        "activity": format!("{mode:?}"),
        "profile": engine.detector.lock().await.screen_profile().as_str(),
        "ema_ms": engine.detector.lock().await.screen_profile().ema_ms(),
        "governor": format!("{gov_mode:?}"),
        "hz": hz,
        "engine_ram_mb": proc.ram_mb,
        "engine_cpu_pct": proc.cpu_pct,
        "sim": engine.sim,
        "ha_online": engine.ha.handoff.lock().await.online,
        "manual_override": engine.ha.handoff.lock().await.manual_override,
        "capture": *engine.capture_backend.lock().await,
        "ui_mode": ui_mode,
        "scene": scene,
        "performance": config::load().performance,
        "auto_switch": config::load().auto_switch,
        "color": color,
        "kelvin": kelvin,
        "auto_paused": auto_paused,
        "active_owner": owner.as_str(),
        "epoch": epoch,
        "legacy": devices.iter().any(|d| !d.v2),
        "rssi": primary.and_then(telemetry_rssi),
        "ip": primary.and_then(telemetry_ip),
        "transport": primary.map(|d| format!("{:?}", d.transport)),
        "rtt_ms": primary.and_then(telemetry_rtt),
        "selected": primary.map(|d| device_id_str(&d.id)),
        "fw": primary.map(|d| d.fw.clone()),
    });
    if let Some(obj) = body.as_object_mut() {
        obj.insert("rx_fps".into(), lamp.get("rx_fps").cloned().unwrap_or(json!(null)));
        obj.insert("dropped_seq".into(), lamp.get("dropped_seq").cloned().unwrap_or(json!(null)));
        obj.insert("crc_err".into(), lamp.get("crc_err").cloned().unwrap_or(json!(null)));
        obj.insert("late_frames".into(), lamp.get("late_frames").cloned().unwrap_or(json!(null)));
        obj.insert("max_gap_ms".into(), lamp.get("max_gap_ms").cloned().unwrap_or(json!(null)));
        obj.insert("led_backend".into(), lamp.get("led_backend").cloned().unwrap_or(json!(null)));
        let tx = crate::output::transport_metrics();
        obj.insert("kbps".into(), tx.get("kbps").cloned().unwrap_or(json!(null)));
        obj.insert("avg_packet_bytes".into(), tx.get("avg_packet_bytes").cloned().unwrap_or(json!(null)));
        obj.insert("delta_ratio".into(), tx.get("delta_ratio").cloned().unwrap_or(json!(null)));
        obj.insert("tx".into(), tx);
        obj.insert("tx_fps".into(), json!(crate::output::measured_tx_fps()));
        obj.insert("capture_fps".into(), json!(pipe.capture_fps));
        obj.insert("capture_ms".into(), json!(pipe.capture_ms));
        obj.insert("map_ms".into(), json!(pipe.map_ms));
        obj.insert("send_ms".into(), json!(pipe.send_ms));
        obj.insert("engine_version".into(), json!(env!("CARGO_PKG_VERSION")));
        obj.insert("accepted_frames".into(), json!(pipe.accepted_frames));
        obj.insert("last_drop_reason".into(), json!(pipe.last_drop_reason));
        obj.insert("active_transport".into(), json!(pipe.active_transport));
        obj.insert("target_device_id".into(), json!(pipe.target_device_id));
        obj.insert("lut_rect_count".into(), json!(pipe.lut_rect_count));
        obj.insert("frame_bytes_avg".into(), json!(crate::output::frame_bytes_avg()));
        obj.insert("last_rgb_sample".into(), json!(pipe.last_rgb_sample));
        obj.insert("music_energy".into(), json!(*engine.music_energy.lock().await));
        obj.insert("music_profile".into(), json!(engine.music_profile.lock().await.clone()));
        obj.insert("light_profile".into(), json!(engine.light_profile.lock().await.clone()));
        obj.insert("stream_encoding".into(), json!(engine.stream_encoding.lock().await.clone()));
        obj.insert("capture_error".into(), json!(engine.capture.lock().await.last_error()));
        let hw_until = *engine.hw_static_until_ms.lock().await;
        let now = crate::runtime::now_ms();
        let hw_left = hw_until.saturating_sub(now);
        obj.insert("hw_static_test".into(), json!(hw_left > 0));
        obj.insert("hw_static_test_left_ms".into(), json!(hw_left));
    }
    Json(body)
}

fn saved_name(id: &str, legacy: Option<&str>) -> String {
    crate::config::load()
        .saved_devices
        .into_iter()
        .find(|d| d.id == id || legacy == Some(d.id.as_str()))
        .map(|d| d.display_name)
        .unwrap_or_default()
}

fn telemetry_rssi(d: &ambilight_core::device::DeviceRecord) -> Option<i32> {
    if matches!(d.transport, ambilight_core::device::TransportKind::Usb) || d.rssi >= 0 {
        None
    } else {
        Some(d.rssi)
    }
}

fn telemetry_ip(d: &ambilight_core::device::DeviceRecord) -> Option<String> {
    d.ip.as_ref().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn telemetry_rtt(d: &ambilight_core::device::DeviceRecord) -> Option<f32> {
    if matches!(d.transport, ambilight_core::device::TransportKind::Usb) {
        Some(0.4)
    } else {
        None
    }
}

fn device_json(d: ambilight_core::device::DeviceRecord, saved: bool) -> Value {
    let id = device_id_str(&d.id);
    let name = saved_name(&id, d.legacy_id.as_deref());
    json!({
        "id": id,
        "legacy_id": d.legacy_id,
        "display_name": name,
        "ip": telemetry_ip(&d),
        "fw": d.fw,
        "led_count": ambilight_core::sanitize_led_count(d.led_count as i64),
        "led_count_pending": false,
        "rssi": telemetry_rssi(&d),
        "v2": d.v2,
        "transport": format!("{:?}", d.transport),
        "usb_path": d.usb_path,
        "rtt_ms": telemetry_rtt(&d),
        "saved": saved,
        "needs_update": !d.v2,
    })
}

async fn devices(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let saved: std::collections::HashSet<String> = crate::config::load()
        .saved_devices
        .into_iter()
        .map(|d| d.id)
        .collect();
    let list = engine.registry.lock().await.list();
    let pending = engine.pending_led.lock().await.clone();
    Json(json!(list
        .into_iter()
        .map(|d| {
            let id = device_id_str(&d.id);
            let is_saved = saved.contains(&id)
                || d.legacy_id.as_ref().is_some_and(|l| saved.contains(l));
            let mut v = device_json(d, is_saved);
            if pending.contains_key(&id) {
                v["led_count_pending"] = json!(true);
            }
            v
        })
        .collect::<Vec<_>>()))
}

async fn monitors() -> Json<Value> {
    Json(json!(list_monitors()))
}

#[derive(Deserialize)]
struct PowerBody {
    on: bool,
}

async fn power(State(engine): State<Arc<Engine>>, Json(body): Json<PowerBody>) -> Json<Value> {
    engine.take_manual_control().await;
    *engine.power.lock().await = body.on;
    if !body.on {
        engine.clear_preview().await;
    }
    crate::output::apply_power(&engine, body.on).await;
    let mut cfg = config::load();
    cfg.saved_power = body.on;
    let _ = config::save(&cfg);
    Json(json!({"ok": true, "on": body.on, "epoch": engine.state_epoch.load(std::sync::atomic::Ordering::SeqCst)}))
}

#[derive(Deserialize)]
struct BriBody {
    v: u8,
}

async fn brightness(State(engine): State<Arc<Engine>>, Json(body): Json<BriBody>) -> Json<Value> {
    let cap = config::load().brightness_cap.min(100);
    let v = body.v.min(100).min(cap);
    engine.take_manual_control().await;
    *engine.brightness.lock().await = v;
    crate::output::apply_brightness(&engine, v).await;
    let mut cfg = config::load();
    cfg.saved_brightness = v;
    let _ = config::save(&cfg);
    Json(json!({"ok": true, "v": v}))
}

#[derive(Deserialize)]
struct OtaPlanBody {
    bytes: u64,
}

async fn ota_plan(Json(body): Json<OtaPlanBody>) -> Json<Value> {
    Json(json!(legacy_ota_fits(body.bytes)))
}

async fn ota_info() -> Json<Value> {
    let path = crate::ota::find_firmware_bin();
    let bytes = path
        .as_ref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        .unwrap_or(0);
    let plan = legacy_ota_fits(bytes);
    Json(json!({
        "bin_found": path.is_some(),
        "path": path.as_ref().map(|p| p.to_string_lossy()),
        "plan": plan,
        "lan_ip": crate::ota::lan_ipv4().map(|ip| ip.to_string()),
        "http_port": crate::ota::OTA_HTTP_PORT,
    }))
}

#[derive(Deserialize)]
struct LegacyOtaBody {
    #[serde(default)]
    id: Option<String>,
}

async fn legacy_ota(State(engine): State<Arc<Engine>>, Json(body): Json<LegacyOtaBody>) -> Json<Value> {
    Json(json!(crate::ota::run_legacy_ota(engine, body.id).await))
}

async fn ota_status(State(engine): State<Arc<Engine>>) -> Json<Value> {
    Json(json!(engine.ota.last.lock().await.clone()))
}

async fn ha_status(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let h = engine.ha.handoff.lock().await;
    Json(json!({
        "online": h.online,
        "manual_override": h.manual_override,
        "sleeping": h.sleeping(),
        "last_home_state": h.last_home_state,
        "last_ha_state": h.last_ha_state,
        "configured": engine.ha.configured(),
    }))
}

async fn ha_config(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let cfg = engine.ha.snapshot();
    let file = config::load();
    Json(json!({
        "url": cfg.url,
        "entity": cfg.entity,
        "token_set": !cfg.token.is_empty() || file.ha_token_set,
        "configured": engine.ha.configured(),
    }))
}

#[derive(Deserialize)]
struct HaConfigBody {
    url: String,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    entity: Option<String>,
}

async fn set_ha_config(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<HaConfigBody>,
) -> Json<Value> {
    let entity = body
        .entity
        .unwrap_or_else(|| engine.ha.snapshot().entity);
    let token_ref = body.token.as_deref();
    if let Err(e) = config::save_ha(&body.url, token_ref, &entity) {
        return Json(json!({"ok": false, "error": e.to_string()}));
    }
    engine.ha.apply(
        body.url.trim().to_string(),
        body.token.clone(),
        entity,
    );
    Json(json!({"ok": true, "configured": engine.ha.configured()}))
}

async fn test_ha(State(engine): State<Arc<Engine>>, Json(body): Json<HaConfigBody>) -> Json<Value> {
    let entity = body
        .entity
        .clone()
        .unwrap_or_else(|| engine.ha.snapshot().entity);
    let token_ref = body.token.as_deref();
    if let Err(e) = config::save_ha(&body.url, token_ref, &entity) {
        return Json(json!({"ok": false, "error": e.to_string()}));
    }
    engine.ha.apply(body.url.trim().to_string(), body.token.clone(), entity.clone());
    let snap = engine.ha.snapshot();
    if snap.url.is_empty() {
        return Json(json!({"ok": false, "error": "missing url"}));
    }
    let url = format!("{}/api/", snap.url.trim_end_matches('/'));
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(3))
        .build()
    {
        Ok(c) => c,
        Err(e) => return Json(json!({"ok": false, "error": e.to_string()})),
    };
    let mut req = client.get(url);
    if !snap.token.is_empty() {
        req = req.bearer_auth(&snap.token);
    }
    match req.send().await {
        Ok(resp) if resp.status().is_success() => {
            Json(json!({"ok": true, "status": resp.status().as_u16()}))
        }
        Ok(resp) => Json(json!({"ok": false, "error": format!("HTTP {}", resp.status())})),
        Err(e) => Json(json!({"ok": false, "error": e.to_string()})),
    }
}

async fn get_config() -> Json<Value> {
    let mut cfg = config::load();
    cfg.ha_token_set = cfg.ha_token_set || !config::load_ha().token.is_empty();
    Json(json!({
        "config": cfg,
        "log_path": config::log_path().to_string_lossy(),
        "config_path": config::config_path().to_string_lossy(),
    }))
}

async fn set_config(State(engine): State<Arc<Engine>>, Json(body): Json<AppConfig>) -> Json<Value> {
    let mut cfg = config::load();
    let was_auto = cfg.auto_switch;
    cfg.manual_ip = body.manual_ip;
    cfg.startup_mode = body.startup_mode;
    cfg.capture = body.capture;
    cfg.brightness_cap = body.brightness_cap.min(100);
    cfg.wake = body.wake;
    cfg.start_with_windows = body.start_with_windows;
    cfg.start_minimized = body.start_minimized;
    cfg.auto_switch = body.auto_switch;
    cfg.allow_auto_music = body.allow_auto_music;
    cfg.performance = body.performance;
    cfg.debug_color_log = body.debug_color_log;
    cfg.startup_mode = config::migrate_mode(&cfg.startup_mode);
    cfg.stream_encoding = if body.stream_encoding == "compat" {
        "compat".into()
    } else {
        "auto".into()
    };
    if !body.ha_url.is_empty() {
        cfg.ha_url = body.ha_url;
    }
    if !body.ha_entity.is_empty() {
        cfg.ha_entity = body.ha_entity;
    }
    match config::save(&cfg) {
        Ok(()) => {
            if was_auto && !cfg.auto_switch {
                engine.take_stream_control().await;
                engine
                    .detector
                    .lock()
                    .await
                    .set_manual(Some(ActivityMode::Desktop));
                *engine.scene.lock().await = "neutral".into();
            }
            Json(json!({"ok": true}))
        }
        Err(e) => Json(json!({"ok": false, "error": e.to_string()})),
    }
}

#[derive(Deserialize)]
struct OverrideBody {
    on: bool,
}

async fn set_override(State(engine): State<Arc<Engine>>, Json(body): Json<OverrideBody>) -> Json<Value> {
    if body.on {
        engine.take_manual_control().await;
        engine.detector.lock().await.set_manual(Some(ActivityMode::Desktop));
    } else {
        engine.resume_auto().await;
    }
    Json(json!({"ok": true, "on": body.on}))
}

#[derive(Deserialize)]
struct WizardBody {
    on: bool,
}

async fn set_wizard(State(engine): State<Arc<Engine>>, Json(body): Json<WizardBody>) -> Json<Value> {
    if body.on {
        engine.begin_wizard().await;
    } else {
        engine.end_wizard().await;
    }
    Json(json!({"ok": true, "on": body.on, "active_owner": engine.active_owner().await.as_str()}))
}

#[derive(Deserialize)]
struct ModeBody {
    mode: String,
}

async fn set_mode(State(engine): State<Arc<Engine>>, Json(body): Json<ModeBody>) -> Json<Value> {
    let mode = config::migrate_mode(&body.mode);
    match mode.as_str() {
        "light" => {
            engine.take_manual_control().await;
            *engine.ui_mode.lock().await = "light".into();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Idle));
        }
        "music" => {
            engine.clear_preview().await;
            engine.take_stream_control().await;
            *engine.ui_mode.lock().await = "music".into();
            ambilight_desktop::start_loopback();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Music));
        }
        "screen" => {
            engine.clear_preview().await;
            *engine.ui_mode.lock().await = "screen".into();
            if crate::config::load().auto_switch {
                engine.resume_auto().await;
                *engine.ui_mode.lock().await = "screen".into();
            } else {
                engine.take_stream_control().await;
                engine.detector.lock().await.set_manual(Some(ActivityMode::Desktop));
            }
        }
        _ => {
            *engine.ui_mode.lock().await = mode.clone();
        }
    }
    engine.rebuild_lut().await;
    Json(json!({"ok": true, "mode": mode}))
}

#[derive(Deserialize)]
struct SceneBody {
    scene: String,
}

async fn set_scene(State(engine): State<Arc<Engine>>, Json(body): Json<SceneBody>) -> Json<Value> {
    let scene = body.scene.to_ascii_lowercase();
    engine.take_manual_control().await;
    *engine.scene.lock().await = scene.clone();
    match scene.as_str() {
        "movie" | "cinema" => {
            *engine.ui_mode.lock().await = "screen".into();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Movie));
        }
        "gaming" => {
            *engine.ui_mode.lock().await = "screen".into();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Gaming));
        }
        "desktop" | "neutral" => {
            *engine.ui_mode.lock().await = "screen".into();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Desktop));
        }
        "home" => {
            *engine.ui_mode.lock().await = "light".into();
            engine.detector.lock().await.set_manual(Some(ActivityMode::Idle));
        }
        _ => {}
    }
    engine.rebuild_lut().await;
    Json(json!({"ok": true, "scene": scene}))
}

#[derive(Deserialize)]
struct ColorBody {
    r: u8,
    g: u8,
    b: u8,
    #[serde(default)]
    kelvin: Option<u16>,
}

#[derive(Deserialize)]
struct EnergyBody {
    v: u8,
}

async fn set_music_energy(State(engine): State<Arc<Engine>>, Json(body): Json<EnergyBody>) -> Json<Value> {
    let v = body.v.min(100);
    *engine.music_energy.lock().await = v;
    let mut cfg = config::load();
    cfg.music_energy = v;
    let _ = config::save(&cfg);
    Json(json!({"ok": true, "v": v}))
}

#[derive(Deserialize)]
struct ProfileBody {
    profile: String,
}

async fn set_music_profile(State(engine): State<Arc<Engine>>, Json(body): Json<ProfileBody>) -> Json<Value> {
    let profile = config::normalize_music_profile(&body.profile);
    engine.take_manual_control().await;
    engine.clear_preview().await;
    engine.take_stream_control().await;
    *engine.ui_mode.lock().await = "music".into();
    *engine.music_profile.lock().await = profile.clone();
    ambilight_desktop::start_loopback();
    engine.detector.lock().await.set_manual(Some(ActivityMode::Music));
    let mut cfg = config::load();
    cfg.music_profile = profile.clone();
    let _ = config::save(&cfg);
    Json(json!({"ok": true, "profile": profile}))
}

async fn set_light_profile(State(engine): State<Arc<Engine>>, Json(body): Json<ProfileBody>) -> Json<Value> {
    let profile = config::normalize_light_profile(&body.profile);
    let Some((rgb, kelvin)) = config::light_profile_look(&profile) else {
        return Json(json!({"ok": false, "error": "unknown profile"}));
    };
    engine.take_manual_control().await;
    *engine.ui_mode.lock().await = "light".into();
    *engine.light_profile.lock().await = profile.clone();
    *engine.color.lock().await = rgb;
    *engine.kelvin.lock().await = kelvin;
    engine.detector.lock().await.set_manual(Some(ActivityMode::Idle));
    let mut cfg = config::load();
    cfg.light_profile = profile.clone();
    let _ = config::save(&cfg);
    crate::output::apply_color(&engine, rgb).await;
    Json(json!({"ok": true, "profile": profile, "color": rgb, "kelvin": kelvin}))
}

async fn set_color(State(engine): State<Arc<Engine>>, Json(body): Json<ColorBody>) -> Json<Value> {
    engine.take_manual_control().await;
    *engine.color.lock().await = [body.r, body.g, body.b];
    if let Some(k) = body.kelvin {
        *engine.kelvin.lock().await = k.clamp(2000, 6500);
    }
    *engine.light_profile.lock().await = "custom".into();
    *engine.ui_mode.lock().await = "light".into();
    let mut cfg = config::load();
    cfg.light_profile = "custom".into();
    let _ = config::save(&cfg);
    crate::output::apply_color(&engine, [body.r, body.g, body.b]).await;
    Json(json!({"ok": true}))
}

#[derive(Deserialize)]
struct SelectBody {
    id: String,
}

async fn select_device(State(engine): State<Arc<Engine>>, Json(body): Json<SelectBody>) -> Json<Value> {
    *engine.selected_id.lock().await = Some(body.id.clone());
    Json(json!({"ok": true, "id": body.id}))
}

#[derive(Deserialize)]
struct PerfBody {
    mode: String,
}

async fn set_performance(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<PerfBody>,
) -> Json<Value> {
    let mut gov = engine.governor.lock().await;
    match body.mode.to_ascii_lowercase().as_str() {
        "eco" => gov.force(Some(GovernorMode::Eco)),
        "smooth" => gov.force(Some(GovernorMode::Full)),
        _ => gov.force(None),
    }
    let mut cfg = config::load();
    cfg.performance = body.mode;
    let _ = config::save(&cfg);
    Json(json!({"ok": true, "hz": gov.target_hz()}))
}

async fn reconnect(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let list = engine.active_scan(None).await;
    Json(json!({"ok": true, "devices": list.len()}))
}

#[derive(Deserialize)]
struct ScanBody {
    #[serde(default)]
    ip: Option<String>,
}

async fn scan_devices(State(engine): State<Arc<Engine>>, Json(body): Json<ScanBody>) -> Json<Value> {
    let saved: std::collections::HashSet<String> = crate::config::load()
        .saved_devices
        .into_iter()
        .map(|d| d.id)
        .collect();
    let list = match tokio::time::timeout(
        std::time::Duration::from_secs(5),
        engine.active_scan(body.ip),
    )
    .await
    {
        Ok(list) => list,
        Err(_) => engine.registry.lock().await.list(),
    };
    Json(json!({
        "ok": true,
        "lamps": list.into_iter().map(|d| {
            let id = device_id_str(&d.id);
            let is_saved = saved.contains(&id)
                || d.legacy_id.as_ref().is_some_and(|l| saved.contains(l));
            device_json(d, is_saved)
        }).collect::<Vec<_>>()
    }))
}

#[derive(Deserialize)]
struct AddBody {
    id: String,
}

async fn add_device(State(engine): State<Arc<Engine>>, Json(body): Json<AddBody>) -> Json<Value> {
    let id = body.id.trim().to_string();
    if id.is_empty() {
        return Json(json!({"ok": false, "error": "missing id"}));
    }
    if engine.registry.lock().await.get(&id).is_none() {
        return Json(json!({"ok": false, "error": "lamp not found"}));
    }
    let ok = engine.persist_device(&id).await;
    *engine.selected_id.lock().await = Some(id.clone());
    Json(json!({"ok": ok, "id": id}))
}

async fn layout(State(engine): State<Arc<Engine>>) -> Json<Value> {
    Json(json!(engine.strips.lock().await.clone()))
}

async fn set_layout(
    State(engine): State<Arc<Engine>>,
    Json(strips): Json<Vec<ambilight_core::mapping::StripDevice>>,
) -> Json<Value> {
    let mut strips = strips;
    for strip in strips.iter_mut() {
        if let Some(layout) = strip.layout.as_mut() {
            ambilight_core::mapping::normalize_layout(layout, strip.led_count);
        }
    }
    *engine.strips.lock().await = strips;
    engine.align_strips_to_devices().await;
    engine.rebuild_lut().await;
    let mut cfg = config::load();
    cfg.saved_layout = engine.strips.lock().await.clone();
    let _ = config::save(&cfg);
    Json(json!({"ok": true}))
}

#[cfg(test)]
mod telemetry_tests {
    use super::*;
    use ambilight_core::device::{DeviceRecord, TransportKind};
    use ambilight_core::protocol::DeviceId;

    fn usb_rec() -> DeviceRecord {
        DeviceRecord {
            id: DeviceId::new("al-d4cbada4"),
            legacy_id: Some("AFCBADA4".into()),
            ip: Some(String::new()),
            usb_path: Some("COM5".into()),
            fw: "2.0.0".into(),
            led_count: 0,
            rssi: 0,
            v2: true,
            transport: TransportKind::Usb,
            last_seen_ms: 1,
        }
    }

    #[test]
    fn quick_status_usb_nulls() {
        let d = usb_rec();
        assert_eq!(telemetry_rssi(&d), None);
        assert_eq!(telemetry_ip(&d), None);
        assert_eq!(telemetry_rtt(&d), Some(0.4));
    }
}

async fn chase(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let mut t = engine.chase_tick.lock().await;
    *t = t.wrapping_add(1);
    let leds = engine
        .strips
        .lock()
        .await
        .first()
        .map(|s| s.led_count)
        .unwrap_or(60);
    let idx = ambilight_core::mapping::chase_index(leds, *t);
    let count = if leds >= 1 { leds } else { 60 };
    let chase = if count <= 1 {
        0.0
    } else {
        idx as f32 / (count as f32 - 1.0)
    };
    let device_id = engine.selected_id.lock().await.clone().unwrap_or_default();
    if !device_id.is_empty() {
        engine.refresh_wizard_lease().await;
        engine
            .set_preview(crate::runtime::PreviewState {
                active: true,
                device_id,
                mode: "layout".into(),
                count,
                pin: chase,
                chase,
                chase_on: true,
                wrap: true,
            })
            .await;
    }
    Json(json!({"led": idx, "tick": *t}))
}

#[derive(Deserialize)]
struct PreviewBody {
    id: Option<String>,
    on: Option<bool>,
    mode: Option<String>,
    count: Option<i64>,
    pin: Option<f32>,
    chase: Option<f32>,
    chase_on: Option<bool>,
    wrap: Option<bool>,
}

async fn wizard_preview(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<PreviewBody>,
) -> Json<Value> {
    if body.on == Some(false) {
        if engine.active_owner().await == ambilight_core::owner::LeaseOwner::Wizard {
            return Json(json!({"ok": true, "on": true, "held": true}));
        }
        engine.clear_preview().await;
        return Json(json!({"ok": true, "on": false}));
    }
    let count = ambilight_core::sanitize_led_count(body.count.unwrap_or(0));
    let id = body.id.unwrap_or_default();
    if count == 0 || id.trim().is_empty() {
        return Json(json!({"ok": false, "error": "invalid preview"}));
    }
    let wizard = engine.active_owner().await == ambilight_core::owner::LeaseOwner::Wizard;
    let explicit_chase = body.chase_on.unwrap_or(false);
    if !wizard && !explicit_chase {
        return Json(json!({"ok": false, "error": "preview requires wizard or explicit chase"}));
    }
    engine.refresh_wizard_lease().await;
    let mode = body.mode.unwrap_or_else(|| "layout".into());
    engine
        .set_preview(crate::runtime::PreviewState {
            active: true,
            device_id: id.trim().to_string(),
            mode,
            count,
            pin: body.pin.unwrap_or(0.0).clamp(0.0, 1.0),
            chase: body.chase.unwrap_or(0.0).clamp(0.0, 1.0),
            chase_on: body.chase_on.unwrap_or(false),
            wrap: body.wrap.unwrap_or(false),
        })
        .await;
    Json(json!({"ok": true, "on": true, "count": count}))
}

#[derive(Deserialize)]
struct LedCountBody {
    id: String,
    count: i64,
}

async fn set_led_count(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<LedCountBody>,
) -> Json<Value> {
    let count = ambilight_core::sanitize_led_count(body.count);
    if count == 0 {
        return Json(json!({"ok": false, "error": "invalid led_count"}));
    }
    let snap = engine
        .save_device_setup(body.id.trim(), count, None, None)
        .await;
    Json(snap)
}

#[derive(Deserialize)]
struct SetupBody {
    id: String,
    count: i64,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    strips: Option<Vec<ambilight_core::mapping::StripDevice>>,
}

async fn save_device_setup(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<SetupBody>,
) -> Json<Value> {
    let count = ambilight_core::sanitize_led_count(body.count);
    if count == 0 {
        return Json(json!({"ok": false, "error": "invalid led_count"}));
    }
    Json(
        engine
            .save_device_setup(
                body.id.trim(),
                count,
                body.strips,
                body.name.as_deref(),
            )
            .await,
    )
}

#[derive(Deserialize)]
struct RenameBody {
    id: String,
    name: String,
}

async fn rename_device(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<RenameBody>,
) -> Json<Value> {
    let ok = engine.set_display_name(body.id.trim(), &body.name).await;
    Json(json!({"ok": ok, "display_name": body.name.trim()}))
}

#[derive(Deserialize)]
struct IdBody {
    id: String,
}

async fn identify_device(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<IdBody>,
) -> Json<Value> {
    let rec = engine.registry.lock().await.get(body.id.trim()).cloned();
    let Some(rec) = rec else {
        return Json(json!({"ok": false, "error": "lamp not found"}));
    };
    let ok = crate::lamp::identify_lamp(&rec).await;
    Json(json!({"ok": ok}))
}

#[derive(Deserialize)]
struct CalibrateBody {
    id: String,
    count: i64,
}

async fn calibrate_device(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<CalibrateBody>,
) -> Json<Value> {
    let count = ambilight_core::sanitize_led_count(body.count);
    if count == 0 {
        return Json(json!({"ok": false, "error": "invalid led_count"}));
    }
    let rec = engine.registry.lock().await.get(body.id.trim()).cloned();
    let Some(rec) = rec else {
        return Json(json!({"ok": false, "error": "lamp not found"}));
    };
    engine.refresh_wizard_lease().await;
    engine
        .set_preview(crate::runtime::PreviewState {
            active: true,
            device_id: rec.id.0.clone(),
            mode: "count".into(),
            count,
            pin: 1.0,
            chase: 1.0,
            chase_on: false,
            wrap: false,
        })
        .await;
    Json(json!({"ok": true, "count": count}))
}

async fn remove_device(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<IdBody>,
) -> Json<Value> {
    let id = body.id.trim().to_string();
    let rec = engine.registry.lock().await.get(&id).cloned();
    let mut cfg = crate::config::load();
    cfg.saved_devices.retain(|d| {
        d.id != id
            && rec
                .as_ref()
                .and_then(|r| r.legacy_id.as_deref())
                != Some(d.id.as_str())
    });
    let ok = crate::config::save(&cfg).is_ok();
    Json(json!({"ok": ok}))
}

async fn get_scan_margins(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let margins = engine.scan_margins.lock().await.clone();
    let monitors = list_monitors();
    let mut out = serde_json::Map::new();
    for mon in &monitors {
        let mut m = margins
            .get(&mon.monitor_stable_id)
            .copied()
            .unwrap_or_default();
        ambilight_core::scan::clamp_margins(&mut m);
        out.insert(
            mon.monitor_stable_id.clone(),
            json!({
                "margins": m,
                "logical_w": mon.logical_w,
                "logical_h": mon.logical_h,
                "logical_x": mon.logical_x,
                "logical_y": mon.logical_y,
            }),
        );
    }
    Json(json!({ "ok": true, "monitors": out, "margins": margins }))
}

#[derive(Deserialize)]
struct ScanMarginsBody {
    monitor_stable_id: String,
    margins: ambilight_core::scan::ScanMargins,
}

async fn set_scan_margins(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<ScanMarginsBody>,
) -> Json<Value> {
    let mut margins = body.margins;
    ambilight_core::scan::clamp_margins(&mut margins);
    engine
        .scan_margins
        .lock()
        .await
        .insert(body.monitor_stable_id.clone(), margins);
    engine.rebuild_lut().await;
    refresh_overlay_if_on(&engine).await;
    let snapshot = engine.scan_margins.lock().await.clone();
    let engine2 = engine.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(350)).await;
        let mut cfg = config::load();
        cfg.scan_margins = engine2.scan_margins.lock().await.clone();
        let _ = config::save(&cfg);
    });
    Json(json!({ "ok": true, "margins": snapshot.get(&body.monitor_stable_id).copied().unwrap_or(margins) }))
}

#[derive(Deserialize)]
struct ResetMarginsBody {
    monitor_stable_id: String,
}

async fn reset_scan_margins(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<ResetMarginsBody>,
) -> Json<Value> {
    engine
        .scan_margins
        .lock()
        .await
        .insert(body.monitor_stable_id.clone(), Default::default());
    engine.rebuild_lut().await;
    refresh_overlay_if_on(&engine).await;
    let mut cfg = config::load();
    cfg.scan_margins = engine.scan_margins.lock().await.clone();
    let _ = config::save(&cfg);
    Json(json!({ "ok": true }))
}

async fn overlay_request(engine: &Engine, on: bool, highlight: String, led_dots: bool) -> OverlayRequest {
    let margins = engine.scan_margins.lock().await.clone();
    let monitors = list_monitors()
        .into_iter()
        .map(|m| OverlayMonitorState {
            id: m.monitor_stable_id.clone(),
            x: m.logical_x,
            y: m.logical_y,
            w: m.logical_w,
            h: m.logical_h,
            dpi_scale: m.dpi_scale,
            margins: margins.get(&m.monitor_stable_id).copied().unwrap_or_default(),
        })
        .collect();
    OverlayRequest {
        on,
        highlight,
        led_dots,
        monitors,
    }
}

async fn refresh_overlay_if_on(engine: &Engine) {
    let st = overlay_status();
    if !st.on {
        return;
    }
    let req = overlay_request(engine, true, String::new(), false).await;
    let _ = tokio::task::spawn_blocking(move || apply_overlay(req)).await;
}

async fn get_overlay() -> Json<Value> {
    Json(serde_json::to_value(overlay_status()).unwrap_or(json!({"on": false})))
}

#[derive(Deserialize)]
struct OverlayBody {
    #[serde(default)]
    on: Option<bool>,
    #[serde(default)]
    highlight: Option<String>,
    #[serde(default)]
    led_dots: Option<bool>,
}

async fn set_overlay(State(engine): State<Arc<Engine>>, Json(body): Json<OverlayBody>) -> Json<Value> {
    // Overlay turns on only when the client sends explicit `"on": true`.
    let on = matches!(body.on, Some(true));
    let highlight = body.highlight.unwrap_or_default();
    let led_dots = body.led_dots.unwrap_or(false);
    let req = overlay_request(&engine, on, highlight, led_dots).await;
    let status = tokio::task::spawn_blocking(move || apply_overlay(req))
        .await
        .unwrap_or_else(|_| overlay_status());
    Json(json!({
        "ok": true,
        "on": status.on,
        "affinity_ok": status.affinity_ok,
        "hwnds": status.hwnds,
        "warning": status.warning,
    }))
}

async fn scan_lut(State(engine): State<Arc<Engine>>) -> Json<Value> {
    Json(json!(engine.lut.lock().await.clone()))
}

async fn scan_preview(State(engine): State<Arc<Engine>>) -> Json<Value> {
    let lut = engine.lut.lock().await.clone();
    let frames = engine.last_frames.lock().await.clone();
    let colors = if !lut.leds.is_empty() && !frames.is_empty() {
        ambilight_desktop::sample_lut(&lut, &frames)
    } else {
        Vec::new()
    };
    Json(json!({ "ok": true, "colors": colors, "lut": lut }))
}

#[derive(Deserialize)]
struct CapturePauseBody {
    paused: bool,
}

async fn set_capture_pause(
    State(engine): State<Arc<Engine>>,
    Json(body): Json<CapturePauseBody>,
) -> Json<Value> {
    engine.capture.lock().await.set_paused(body.paused);
    Json(json!({ "ok": true, "paused": body.paused }))
}

async fn hw_static_test(State(engine): State<Arc<Engine>>) -> Json<Value> {
    match crate::output::start_hw_static_test(&engine).await {
        Ok(until) => Json(json!({
            "ok": true,
            "duration_ms": crate::output::HW_STATIC_TEST_MS,
            "until_ms": until,
            "color": crate::output::HW_STATIC_TEST_COLOR,
        })),
        Err(e) => Json(json!({ "ok": false, "error": e })),
    }
}
