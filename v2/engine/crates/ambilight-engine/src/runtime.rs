use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ambilight_core::detector::{ActivityDetector, ActivityMode, ScreenProfile};
use ambilight_core::device::{DeviceRegistry, TransportKind};
use ambilight_core::governor::Governor;
use ambilight_core::mapping::{
    align_strip_to_led_count, build_sampling_lut_ex, ensure_default_layouts, SamplingLut, StripDevice,
};
use ambilight_core::scan::LetterboxPct;
use ambilight_core::owner::{LeaseOwner, OwnerLease};
use ambilight_core::profile::LetterboxState;
use ambilight_core::protocol::{Beacon, DeviceId};
use ambilight_desktop::{list_monitors, sample_activity, sample_process, CaptureHub, FrameRgb};
use tokio::sync::Mutex;

use crate::discovery;
use crate::ha::HaClient;
use crate::mdns;
use crate::sim;
use crate::usb;

pub struct Engine {
    pub sim: bool,
    pub registry: Mutex<DeviceRegistry>,
    pub detector: Mutex<ActivityDetector>,
    pub governor: Mutex<Governor>,
    pub strips: Mutex<Vec<StripDevice>>,
    pub lut: Mutex<SamplingLut>,
    pub capture: Mutex<CaptureHub>,
    pub scan_margins: Mutex<std::collections::HashMap<String, ambilight_core::scan::ScanMargins>>,
    pub last_frames: Mutex<Vec<(String, FrameRgb)>>,
    pub power: Mutex<bool>,
    pub brightness: Mutex<u8>,
    pub ha: HaClient,
    pub chase_tick: Mutex<u32>,
    pub ui_mode: Mutex<String>,
    pub color: Mutex<[u8; 3]>,
    pub kelvin: Mutex<u16>,
    pub scene: Mutex<String>,
    pub selected_id: Mutex<Option<String>>,
    pub auto_user_paused: Mutex<bool>,
    pub lease: Mutex<OwnerLease>,
    pub state_epoch: AtomicU64,
    pub lamp_stats: Mutex<serde_json::Value>,
    pub ota: crate::ota::OtaState,
    pub preview: Mutex<PreviewState>,
    pub letterbox: Mutex<LetterboxState>,
    pub last_rgb: Mutex<Vec<[u8; 3]>>,
    pub last_send_rgb_ms: Mutex<u64>,
    pub last_tx_ms: Mutex<u64>,
    pub hw_static_until_ms: Mutex<u64>,
    pub color_watch: Mutex<ColorWatch>,
    pub pending_led: Mutex<std::collections::HashMap<String, u16>>,
    pub capture_backend: Mutex<&'static str>,
    pub luts: Mutex<std::collections::HashMap<String, SamplingLut>>,
    pub music_energy: Mutex<u8>,
    pub music_profile: Mutex<String>,
    pub light_profile: Mutex<String>,
    pub stream_encoding: Mutex<String>,
    pub pipe: Mutex<PipeDiag>,
}

#[derive(Clone, Debug)]
pub struct PipeDiag {
    pub capture_fps: u32,
    pub last_drop_reason: String,
    pub lut_rect_count: u32,
    pub last_rgb_sample: [u8; 3],
    pub target_device_id: String,
    pub active_transport: String,
    pub frame_bytes_avg: u32,
    pub accepted_frames: u32,
    pub capture_window_ms: u64,
    pub capture_window_n: u32,
    pub capture_ms: f32,
    pub map_ms: f32,
    pub send_ms: f32,
}

impl Default for PipeDiag {
    fn default() -> Self {
        Self {
            capture_fps: 0,
            last_drop_reason: "none".into(),
            lut_rect_count: 0,
            last_rgb_sample: [0, 0, 0],
            target_device_id: String::new(),
            active_transport: String::new(),
            frame_bytes_avg: 0,
            accepted_frames: 0,
            capture_window_ms: 0,
            capture_window_n: 0,
            capture_ms: 0.0,
            map_ms: 0.0,
            send_ms: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct PreviewState {
    pub active: bool,
    pub device_id: String,
    pub mode: String,
    pub count: u16,
    pub pin: f32,
    pub chase: f32,
    pub chase_on: bool,
    pub wrap: bool,
}

#[derive(Clone, Debug, Default)]
pub struct ColorWatch {
    pub frame_hash: u64,
    pub scene: String,
    pub letterbox: (u32, u32, u32, u32),
    pub backend: String,
    pub transport: String,
    pub sample: [u8; 3],
}

impl Default for PreviewState {
    fn default() -> Self {
        Self {
            active: false,
            device_id: String::new(),
            mode: "count".into(),
            count: 0,
            pin: 0.0,
            chase: 0.0,
            chase_on: false,
            wrap: false,
        }
    }
}

impl Engine {
    pub fn new(sim: bool) -> Self {
        Self {
            sim,
            registry: Mutex::new(DeviceRegistry::default()),
            detector: Mutex::new(ActivityDetector::default()),
            governor: Mutex::new(Governor::default()),
            strips: Mutex::new(Vec::new()),
            lut: Mutex::new(SamplingLut::default()),
            capture: Mutex::new(CaptureHub::default()),
            scan_margins: Mutex::new({
                let mut m = crate::config::load().scan_margins;
                for side in m.values_mut() {
                    ambilight_core::scan::clamp_margins(side);
                }
                m
            }),
            last_frames: Mutex::new(Vec::new()),
            power: Mutex::new(crate::config::load().saved_power),
            brightness: Mutex::new(crate::config::load().saved_brightness.min(100)),
            ha: HaClient::load(),
            chase_tick: Mutex::new(0),
            ui_mode: Mutex::new(crate::config::migrate_mode(
                &crate::config::load().startup_mode,
            )),
            color: Mutex::new([255, 176, 92]),
            kelvin: Mutex::new(4000),
            scene: Mutex::new("neutral".into()),
            selected_id: Mutex::new(None),
            auto_user_paused: Mutex::new(false),
            lease: Mutex::new(OwnerLease::default()),
            state_epoch: AtomicU64::new(1),
            lamp_stats: Mutex::new(serde_json::json!({})),
            ota: crate::ota::OtaState::default(),
            preview: Mutex::new(PreviewState::default()),
            letterbox: Mutex::new(LetterboxState::new()),
            last_rgb: Mutex::new(Vec::new()),
            last_send_rgb_ms: Mutex::new(0),
            last_tx_ms: Mutex::new(0),
            hw_static_until_ms: Mutex::new(0),
            color_watch: Mutex::new(ColorWatch::default()),
            pending_led: Mutex::new(std::collections::HashMap::new()),
            capture_backend: Mutex::new(""),
            luts: Mutex::new(std::collections::HashMap::new()),
            music_energy: Mutex::new(crate::config::load().music_energy.min(100)),
            music_profile: Mutex::new(crate::config::load().music_profile),
            light_profile: Mutex::new(crate::config::load().light_profile),
            stream_encoding: Mutex::new(crate::config::load().stream_encoding),
            pipe: Mutex::new(PipeDiag::default()),
        }
    }

    pub async fn bootstrap(self: &Arc<Self>) {
        if self.sim {
            sim::spawn_fake_devices();
        }
        let this = self.clone();
        tokio::spawn(async move {
            discovery::listen_loop(this).await;
        });
        mdns::spawn_browse(self.clone());
        usb::spawn_scan_loop(self.clone());
        crate::ha::spawn(self.clone());
        let capture = self.clone();
        tokio::spawn(async move {
            capture.capture_loop().await;
        });
        let this = self.clone();
        tokio::spawn(async move {
            this.tick_loop().await;
        });
        self.rebuild_lut().await;
        crate::ha::publish_online(self).await;
        let cfg = crate::config::load();
        match cfg.performance.as_str() {
            "eco" => self.governor.lock().await.force(Some(ambilight_core::governor::GovernorMode::Eco)),
            "smooth" => self.governor.lock().await.force(Some(ambilight_core::governor::GovernorMode::Full)),
            _ => self.governor.lock().await.force(None),
        }
        match crate::config::migrate_mode(&cfg.startup_mode).as_str() {
            "light" => self.detector.lock().await.set_manual(Some(ambilight_core::detector::ActivityMode::Idle)),
            "music" => {
                ambilight_desktop::start_loopback();
                self.detector.lock().await.set_manual(Some(ambilight_core::detector::ActivityMode::Music));
            }
            _ => {}
        }
        if !cfg.auto_switch {
            self.take_stream_control().await;
            self.detector.lock().await.set_manual(Some(ambilight_core::detector::ActivityMode::Desktop));
            *self.scene.lock().await = "neutral".into();
        }
        self.restore_saved_devices().await;
        let layout = crate::config::load().saved_layout;
        if !layout.is_empty() {
            *self.strips.lock().await = layout;
        }
        self.align_strips_to_devices().await;
        self.rebuild_lut().await;
        *self.power.lock().await = cfg.saved_power;
        if !cfg.saved_power {
            crate::output::apply_power(self, false).await;
        }
        *self.music_energy.lock().await = cfg.music_energy.min(100);
        *self.music_profile.lock().await = cfg.music_profile.clone();
        *self.light_profile.lock().await = cfg.light_profile.clone();
        if let Some((rgb, kelvin)) = crate::config::light_profile_look(&cfg.light_profile) {
            *self.color.lock().await = rgb;
            *self.kelvin.lock().await = kelvin;
        }
        *self.stream_encoding.lock().await = cfg.stream_encoding.clone();
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
        discovery::ensure_legacy_listener(self.clone()).await;
        discovery::ping_discover(Some(cfg.manual_ip.as_str())).await;
        for saved in &cfg.saved_devices {
            if !saved.ip.is_empty() {
                discovery::ping_discover(Some(saved.ip.as_str())).await;
            }
        }
    }

    async fn restore_saved_devices(&self) {
        let cfg = crate::config::load();
        let now = now_ms();
        let mut reg = self.registry.lock().await;
        for saved in cfg.saved_devices {
            if saved.id.trim().is_empty() {
                continue;
            }
            let ip = if saved.ip.trim().is_empty() {
                None
            } else {
                Some(saved.ip)
            };
            let usb = if saved.usb_path.trim().is_empty() {
                None
            } else {
                Some(saved.usb_path)
            };
            reg.restore_saved(
                ambilight_core::protocol::DeviceId::new(saved.id),
                ip,
                usb,
                saved.fw,
                saved.led_count,
                saved.v2,
                now,
            );
        }
    }

    pub fn bump_epoch(&self) -> u64 {
        self.state_epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub async fn active_owner(&self) -> LeaseOwner {
        let now = now_ms();
        let mut lease = self.lease.lock().await;
        lease.expire_wizard(now);
        lease.active()
    }

    pub async fn auto_allowed(&self) -> bool {
        let paused = *self.auto_user_paused.lock().await;
        if paused {
            return false;
        }
        self.active_owner().await.auto_allowed()
    }

    pub async fn stream_allowed(&self) -> bool {
        self.active_owner().await.stream_allowed()
    }

    pub async fn take_stream_control(&self) {
        let now = now_ms();
        {
            let mut lease = self.lease.lock().await;
            if lease.active() != LeaseOwner::Wizard {
                lease.acquire(LeaseOwner::Stream, now);
            }
        }
        *self.auto_user_paused.lock().await = true;
        self.ha.handoff.lock().await.set_manual_override(true);
        self.bump_epoch();
    }

    pub async fn take_manual_control(&self) {
        let now = now_ms();
        {
            let mut lease = self.lease.lock().await;
            lease.acquire(LeaseOwner::Manual, now);
        }
        *self.auto_user_paused.lock().await = true;
        self.ha.handoff.lock().await.set_manual_override(true);
        self.bump_epoch();
    }

    pub async fn begin_wizard(&self) {
        let now = now_ms();
        {
            let mut lease = self.lease.lock().await;
            lease.acquire(LeaseOwner::Wizard, now);
        }
        *self.auto_user_paused.lock().await = true;
        self.ha.handoff.lock().await.set_manual_override(true);
        self.detector
            .lock()
            .await
            .set_manual(Some(ambilight_core::detector::ActivityMode::Idle));
        self.notify_firmware_calibration(true).await;
        self.bump_epoch();
    }

    pub async fn refresh_wizard_lease(&self) {
        let now = now_ms();
        let mut lease = self.lease.lock().await;
        if lease.active() == LeaseOwner::Wizard {
            lease.acquire(LeaseOwner::Wizard, now);
        }
    }

    pub async fn set_preview(&self, state: PreviewState) {
        *self.preview.lock().await = state;
    }

    pub async fn clear_preview(&self) {
        *self.preview.lock().await = PreviewState::default();
    }

    pub async fn end_wizard(&self) {
        {
            let mut lease = self.lease.lock().await;
            lease.release(LeaseOwner::Wizard, LeaseOwner::Manual);
        }
        self.clear_preview().await;
        self.notify_firmware_calibration(false).await;
        self.on_wizard_released().await;
        self.bump_epoch();
    }

    async fn notify_firmware_calibration(&self, on: bool) {
        let devices = self.registry.lock().await.list();
        for rec in devices {
            if !rec.v2 {
                continue;
            }
            if on {
                let _ = crate::lamp::set_firmware_owner_block(&rec, true).await;
            } else if ambilight_core::uses_calib_single(&rec.fw) {
                let _ = crate::lamp::calibration_exit(&rec).await;
                let _ = crate::lamp::set_firmware_owner_block(&rec, false).await;
            } else {
                let _ = crate::lamp::set_firmware_owner_block(&rec, false).await;
            }
        }
    }

    async fn on_wizard_released(&self) {
        let owner = self.lease.lock().await.active();
        if owner == LeaseOwner::Auto {
            *self.auto_user_paused.lock().await = false;
            self.ha.handoff.lock().await.set_manual_override(false);
            self.detector.lock().await.set_manual(None);
        } else {
            *self.auto_user_paused.lock().await = true;
            self.ha.handoff.lock().await.set_manual_override(true);
        }
    }

    pub async fn resume_auto(&self) {
        {
            let mut lease = self.lease.lock().await;
            if lease.active() == LeaseOwner::Wizard {
                return;
            }
            lease.release(LeaseOwner::Manual, LeaseOwner::Auto);
            if lease.active() != LeaseOwner::Auto {
                lease.acquire(LeaseOwner::Auto, now_ms());
            }
        }
        *self.auto_user_paused.lock().await = false;
        self.ha.handoff.lock().await.set_manual_override(false);
        self.detector.lock().await.set_manual(None);
        self.bump_epoch();
    }

    pub async fn align_strips_to_devices(&self) -> bool {
        let devices = self.registry.lock().await.list();
        let mut strips = self.strips.lock().await;
        let mut changed = false;
        for strip in strips.iter_mut() {
            let Some(rec) = devices.iter().find(|d| {
                d.id.0 == strip.device_id || d.legacy_id.as_deref() == Some(strip.device_id.as_str())
            }) else {
                continue;
            };
            let count = rec.led_count.max(1);
            if strip.led_count != count || strip.device_id != rec.id.0 {
                align_strip_to_led_count(strip, count);
                strip.device_id = rec.id.0.clone();
                changed = true;
            } else if let Some(layout) = strip.layout.as_mut() {
                let before = layout.corners.iter().map(|c| c.led_index).collect::<Vec<_>>();
                ambilight_core::mapping::normalize_layout(layout, count);
                let after = layout.corners.iter().map(|c| c.led_index).collect::<Vec<_>>();
                if before != after {
                    changed = true;
                }
            }
        }
        changed
    }

    pub async fn rebuild_lut(&self) {
        let monitors = list_monitors();
        let devices: Vec<(String, u16)> = self
            .registry
            .lock()
            .await
            .list()
            .into_iter()
            .map(|d| (d.id.0, d.led_count.max(1)))
            .collect();
        if self.align_strips_to_devices().await {
            let mut cfg = crate::config::load();
            cfg.saved_layout = self.strips.lock().await.clone();
            let _ = crate::config::save(&cfg);
        }
        {
            let mut strips = self.strips.lock().await;
            ensure_default_layouts(&monitors, &mut strips, &devices);
        }
        let strips = self.strips.lock().await.clone();
        let mut margins = self.scan_margins.lock().await.clone();
        for m in margins.values_mut() {
            ambilight_core::scan::clamp_margins(m);
        }
        let scene = self.scene.lock().await.clone();
        let cinema = crate::config::load().letterbox && (scene == "cinema" || scene == "movie");
        let letterbox = {
            let lb = self.letterbox.lock().await;
            let frames = self.last_frames.lock().await;
            if let Some((_, f)) = frames.first() {
                let h = f.h.max(1) as f32;
                let w = f.w.max(1) as f32;
                LetterboxPct {
                    top: lb.top as f32 / h * 100.0,
                    bottom: lb.bottom as f32 / h * 100.0,
                    left: lb.left as f32 / w * 100.0,
                    right: lb.right as f32 / w * 100.0,
                }
            } else {
                LetterboxPct::default()
            }
        };
        let mut luts = std::collections::HashMap::new();
        let mut rects = 0u32;
        for strip in &strips {
            let lut = build_sampling_lut_ex(&monitors, std::slice::from_ref(strip), &margins, cinema, letterbox);
            rects = rects.max(lut.leds.iter().filter(|l| l.rect.is_some()).count() as u32);
            luts.insert(strip.device_id.clone(), lut);
        }
        let lut = build_sampling_lut_ex(&monitors, &strips, &margins, cinema, letterbox);
        *self.luts.lock().await = luts;
        *self.lut.lock().await = lut;
        self.pipe.lock().await.lut_rect_count = rects;
    }

    async fn tick_loop(&self) {
        let mut last_frame: Option<ambilight_desktop::FrameRgb> = None;
        let mut last_monitor = String::new();
        let mut last_send_ms = 0u64;
        let mut last_stats_ms = 0u64;
        let mut last_monitors_ms = 0u64;
        let mut monitors = list_monitors();
        let mut last_profile_ms = 0u64;
        let mut blackout_since_ms = 0u64;
        loop {
            let now = now_ms();
            let mut ui_mode = self.ui_mode.lock().await.clone();
            if ui_mode == "pc" {
                ui_mode = "screen".into();
                *self.ui_mode.lock().await = ui_mode.clone();
            }
            let cfg = crate::config::load();
            let mut input = sample_activity(now);
            input.source_screen = ui_mode == "screen";
            input.allow_auto_music = cfg.allow_auto_music && cfg.auto_switch;
            // Alt-Tab must not look like lock. Require a stable lock/sleep/display-off.
            // Real suspend skips the debounce so the HA/OFF handoff can finish before freeze.
            let pc_sleeping = ambilight_desktop::power::sleeping();
            let raw_blackout = input.locked_or_sleep || input.display_off || pc_sleeping;
            if raw_blackout {
                if blackout_since_ms == 0 {
                    blackout_since_ms = now;
                }
            } else {
                blackout_since_ms = 0;
            }
            let blackout =
                pc_sleeping || (raw_blackout && now.saturating_sub(blackout_since_ms) >= 400);
            if blackout {
                let start_handoff = {
                    let mut h = self.ha.handoff.lock().await;
                    if h.sleeping() {
                        false
                    } else {
                        let pwr = *self.power.lock().await;
                        let bri = *self.brightness.lock().await;
                        h.begin_sleep(pwr, bri);
                        true
                    }
                };
                if start_handoff {
                    crate::output::push_sleep_handoff(self).await;
                }
            } else if self.ha.handoff.lock().await.sleeping() {
                let (saved_power, saved_bri) = {
                    let mut h = self.ha.handoff.lock().await;
                    let _ = h.on_pc_wake();
                    h.saved_engine_power()
                };
                *self.power.lock().await = saved_power;
                *self.brightness.lock().await = saved_bri;
                if saved_power {
                    crate::output::apply_power(self, true).await;
                }
                self.bump_epoch();
            }
            {
                let mut lease = self.lease.lock().await;
                if lease.expire_wizard(now) {
                    drop(lease);
                    self.clear_preview().await;
                    self.notify_firmware_calibration(false).await;
                    self.on_wizard_released().await;
                }
            }
            if cfg.auto_switch && self.auto_allowed().await && ui_mode == "screen" {
                let mode = self.detector.lock().await.update(&input);
                if now.saturating_sub(last_profile_ms) >= 200 {
                    last_profile_ms = now;
                    let scene = match mode {
                        ActivityMode::Gaming => "gaming",
                        ActivityMode::Movie => "cinema",
                        ActivityMode::Idle => "neutral",
                        _ => "neutral",
                    };
                    let mut cur = self.scene.lock().await;
                    if *cur != scene && *cur != "home" {
                        *cur = scene.into();
                    }
                }
            } else if cfg.auto_switch && blackout {
                let _ = self.detector.lock().await.update(&input);
            }
            if now.saturating_sub(last_stats_ms) >= 1000 {
                let proc = sample_process();
                let sample = ambilight_core::governor::GovernorSample {
                    engine_cpu_pct: proc.cpu_pct,
                    engine_ram_mb: proc.ram_mb,
                    capture_ms: 0.0,
                    dropped_frames: 0,
                    pc_cpu_pct: proc.cpu_pct,
                    on_battery: false,
                };
                let _ = self.governor.lock().await.update(&sample);
            }
            if now.saturating_sub(last_monitors_ms) >= 1000 {
                last_monitors_ms = now;
                monitors = list_monitors();
            }
            let scene_now = self.scene.lock().await.clone();
            let profile = if ui_mode == "screen" && cfg.auto_switch {
                self.detector.lock().await.screen_profile()
            } else if scene_now == "gaming" {
                ScreenProfile::Gaming
            } else if scene_now == "cinema" || scene_now == "movie" {
                ScreenProfile::Cinema
            } else {
                ScreenProfile::Neutral
            };
            let gov_hz = self.governor.lock().await.target_hz();
            let usb_live = {
                let devices = self.registry.lock().await.list();
                let selected = self.selected_id.lock().await.clone();
                devices.iter().any(|d| {
                    selected.as_ref().is_some_and(|id| d.id.0 == *id) && d.usb_path.as_ref().is_some_and(|p| !p.is_empty())
                })
            };
            let preview_on = self.preview.lock().await.active;
            let hz = if preview_on {
                20
            } else if ui_mode == "screen" && (scene_now == "gaming" || !cfg.auto_switch) {
                if cfg.performance == "eco" && scene_now != "gaming" {
                    20
                } else if usb_live {
                    60
                } else {
                    40
                }
            } else if ui_mode == "screen" {
                profile.target_hz(gov_hz).max(1) as u64
            } else if ui_mode == "music" {
                30
            } else {
                8
            };
            if ui_mode == "music" {
                ambilight_desktop::start_loopback();
            }
            let need_capture = !blackout && ui_mode == "screen";
            let _ = (need_capture, last_frame.as_ref(), last_monitor.as_str(), profile);
            if self.selected_id.lock().await.is_none() {
                let devices = self.registry.lock().await.list();
                if let Some(dev) = devices
                    .iter()
                    .find(|d| d.v2 && d.usb_path.as_ref().is_some_and(|p| !p.is_empty()))
                    .or_else(|| devices.iter().find(|d| d.v2))
                    .or_else(|| devices.first())
                {
                    *self.selected_id.lock().await = Some(dev.id.0.clone());
                }
            }
            if now.saturating_sub(last_send_ms) >= 1000 / hz.max(1) {
                last_send_ms = now;
                let hw_until = *self.hw_static_until_ms.lock().await;
                if hw_until > 0 && now >= hw_until {
                    *self.hw_static_until_ms.lock().await = 0;
                }
                if blackout {
                    // Handoff already ran once. Preview, HW test, and keepalive stay quiet.
                } else if self.preview.lock().await.active {
                    crate::output::push_preview(self).await;
                } else if *self.hw_static_until_ms.lock().await > now {
                    crate::output::push_hw_static_test(self).await;
                } else if self.stream_allowed().await {
                    crate::output::push_lights(self).await;
                }
            }
            if now.saturating_sub(last_stats_ms) >= 1000 {
                last_stats_ms = now;
                let selected = self.selected_id.lock().await.clone();
                let rec = {
                    let devices = self.registry.lock().await.list();
                    selected
                        .as_ref()
                        .and_then(|id| devices.iter().find(|d| d.id.0 == *id).cloned())
                        .or_else(|| devices.into_iter().find(|d| d.v2))
                };
                if let Some(rec) = rec {
                    if rec.ip.as_deref().is_some_and(|s| !s.is_empty()) {
                        if let Some(st) = crate::lamp::fetch_status(&rec).await {
                            *self.lamp_stats.lock().await = st;
                        }
                    }
                }
            }
            let sleep_ms = if need_capture {
                (1000 / hz.max(1)).clamp(8, 50)
            } else if ui_mode == "music" {
                16
            } else {
                80
            };
            tokio::time::sleep(std::time::Duration::from_millis(sleep_ms)).await;
        }
    }

    async fn capture_loop(&self) {
        let mut last_monitors_ms = 0u64;
        let mut monitors = list_monitors();
        loop {
            let now = now_ms();
            let ui_mode = self.ui_mode.lock().await.clone();
            let cfg = crate::config::load();
            if now.saturating_sub(last_monitors_ms) >= 1000 {
                last_monitors_ms = now;
                monitors = list_monitors();
            }
            if ui_mode == "screen" || ui_mode == "pc" {
                let capture_started = std::time::Instant::now();
                let ids: Vec<String> = monitors.iter().map(|m| m.monitor_stable_id.clone()).collect();
                let mut frames = self.last_frames.lock().await.clone();
                let mut letterbox_dirty = false;
                let mut got_new = false;
                let profile = if cfg.auto_switch {
                    self.detector.lock().await.screen_profile()
                } else {
                    ScreenProfile::Neutral
                };
                for mon in &monitors {
                    let grabbed = {
                        let mut cap = self.capture.lock().await;
                        cap.retain_ids(&ids);
                        let frame = cap.grab_if_needed(mon, now);
                        *self.capture_backend.lock().await = cap.backend();
                        frame
                    };
                    if grabbed.is_some() {
                        got_new = true;
                    }
                    let frame = grabbed.or_else(|| {
                        frames
                            .iter()
                            .find(|(id, _)| id == &mon.monitor_stable_id)
                            .map(|(_, f)| f.clone())
                    });
                    if let Some(frame) = frame {
                        if monitors.first().map(|m| m.monitor_stable_id.as_str())
                            == Some(mon.monitor_stable_id.as_str())
                            && cfg.letterbox
                        {
                            let before = {
                                let lb = self.letterbox.lock().await;
                                (lb.top, lb.bottom, lb.left, lb.right)
                            };
                            self.letterbox.lock().await.update(
                                &frame.rgb,
                                frame.w,
                                frame.h,
                                now,
                                profile.crop_letterbox(),
                            );
                            let after = {
                                let lb = self.letterbox.lock().await;
                                (lb.top, lb.bottom, lb.left, lb.right)
                            };
                            if before != after {
                                letterbox_dirty = true;
                            }
                        }
                        if let Some(slot) = frames.iter_mut().find(|(id, _)| id == &mon.monitor_stable_id)
                        {
                            slot.1 = frame;
                        } else {
                            frames.push((mon.monitor_stable_id.clone(), frame));
                        }
                    }
                }
                *self.last_frames.lock().await = frames;
                if letterbox_dirty || self.lut.lock().await.leds.iter().all(|l| l.rect.is_none()) {
                    self.rebuild_lut().await;
                }
                self.pipe.lock().await.capture_ms = capture_started.elapsed().as_secs_f32() * 1000.0;
                if got_new {
                    let mut pipe = self.pipe.lock().await;
                    if pipe.capture_window_ms == 0 {
                        pipe.capture_window_ms = now;
                    }
                    pipe.capture_window_n = pipe.capture_window_n.saturating_add(1);
                    if now.saturating_sub(pipe.capture_window_ms) >= 1000 {
                        pipe.capture_fps = pipe.capture_window_n;
                        pipe.capture_window_n = 0;
                        pipe.capture_window_ms = now;
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(16)).await;
        }
    }

    pub async fn upsert_beacon(&self, text: &str, ip: &str, legacy_port: bool) {
        let beacon = if legacy_port {
            ambilight_core::parse_legacy_pong(text, ip)
        } else {
            ambilight_core::parse_beacon(text).map(|mut b| {
                if b.ip.is_empty() {
                    b.ip = ip.to_string();
                }
                b
            })
        };
        if let Some(b) = beacon {
            self.upsert_resolved(b).await;
        }
    }

    pub async fn upsert_resolved(&self, beacon: Beacon) {
        self.registry
            .lock()
            .await
            .upsert_beacon(beacon, now_ms(), TransportKind::Wifi);
    }

    pub async fn attach_usb(&self, id: DeviceId, path: String) {
        self.registry.lock().await.attach_usb(id, path, now_ms());
    }

    pub async fn attach_usb_hit(&self, hit: crate::usb::UsbHit, path: String) {
        let id = DeviceId::new(hit.id.clone());
        {
            let mut reg = self.registry.lock().await;
            if let Some(existing) = reg.get(&hit.id).cloned() {
                let beacon = ambilight_core::protocol::Beacon {
                    id: id.clone(),
                    legacy_id: hit.legacy_id.clone().or(existing.legacy_id),
                    fw: prefer_fw(&existing.fw, &hit.fw),
                    led_count: if hit.led_count == 0 {
                        existing.led_count
                    } else {
                        hit.led_count
                    },
                    ip: existing.ip.unwrap_or_default(),
                    rssi: existing.rssi,
                    v2: hit.v2 || existing.v2,
                };
                reg.upsert_beacon(beacon, now_ms(), TransportKind::Usb);
            } else {
                let beacon = ambilight_core::protocol::Beacon {
                    id: id.clone(),
                    legacy_id: hit.legacy_id.clone(),
                    fw: hit.fw.clone(),
                    led_count: hit.led_count,
                    ip: String::new(),
                    rssi: 0,
                    v2: hit.v2,
                };
                reg.upsert_beacon(beacon, now_ms(), TransportKind::Usb);
            }
            reg.attach_usb(id, path, now_ms());
        }
    }

    pub async fn detach_usb(&self, path: &str) {
        self.registry.lock().await.detach_usb(path);
    }

    pub async fn persist_device(&self, id: &str) -> bool {
        let rec = {
            let reg = self.registry.lock().await;
            reg.get(id).cloned()
        };
        let Some(rec) = rec else {
            return false;
        };
        let mut cfg = crate::config::load();
        let prev_name = cfg
            .saved_devices
            .iter()
            .find(|d| d.id == rec.id.0 || rec.legacy_id.as_deref() == Some(d.id.as_str()))
            .map(|d| d.display_name.clone())
            .unwrap_or_default();
        cfg.saved_devices.retain(|d| {
            d.id != rec.id.0 && rec.legacy_id.as_deref() != Some(d.id.as_str())
        });
        cfg.saved_devices.push(crate::config::SavedDevice {
            id: rec.id.0.clone(),
            ip: rec.ip.clone().unwrap_or_default(),
            usb_path: rec.usb_path.clone().unwrap_or_default(),
            fw: rec.fw.clone(),
            led_count: rec.led_count,
            v2: rec.v2,
            display_name: prev_name,
        });
        if rec.ip.as_ref().map(|s| !s.is_empty()).unwrap_or(false) && cfg.manual_ip.is_empty() {
            cfg.manual_ip = rec.ip.clone().unwrap_or_default();
        }
        crate::config::save(&cfg).is_ok()
    }

    pub async fn active_scan(self: &Arc<Self>, manual_ip: Option<String>) -> Vec<ambilight_core::device::DeviceRecord> {
        let cfg_ip = crate::config::load().manual_ip;
        let ip = manual_ip
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if cfg_ip.trim().is_empty() {
                    None
                } else {
                    Some(cfg_ip)
                }
            });
        discovery::ensure_legacy_listener(self.clone()).await;
        discovery::ping_discover(ip.as_deref()).await;
        if let Some(ref target) = ip {
            probe_http_lamp(self, target).await;
        }
        let usb_hits = tokio::task::spawn_blocking(crate::usb::scan_all_ports)
            .await
            .unwrap_or_default();
        for hit in usb_hits {
            let path = hit.port.clone();
            self.attach_usb_hit(hit, path).await;
        }
        tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
        discovery::ping_discover(ip.as_deref()).await;
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
        self.registry.lock().await.list()
    }

    pub async fn set_led_count(&self, device_id: &str, count: u16) -> bool {
        let count = ambilight_core::sanitize_led_count(count as i64);
        if count == 0 {
            return false;
        }
        let rec = {
            let mut reg = self.registry.lock().await;
            if !reg.set_led_count(device_id, count) {
                return false;
            }
            reg.get(device_id).cloned()
        };
        let Some(rec) = rec else {
            return false;
        };
        {
            let mut strips = self.strips.lock().await;
            for strip in strips.iter_mut() {
                if strip.device_id == rec.id.0
                    || rec.legacy_id.as_deref() == Some(strip.device_id.as_str())
                {
                    align_strip_to_led_count(strip, count);
                    strip.device_id = rec.id.0.clone();
                }
            }
        }
        self.rebuild_lut().await;
        let mut cfg = crate::config::load();
        if let Some(saved) = cfg.saved_devices.iter_mut().find(|d| {
            d.id == rec.id.0 || rec.legacy_id.as_deref() == Some(d.id.as_str())
        }) {
            saved.led_count = count;
            saved.id = rec.id.0.clone();
        } else {
            cfg.saved_devices.push(crate::config::SavedDevice {
                id: rec.id.0.clone(),
                ip: rec.ip.clone().unwrap_or_default(),
                usb_path: rec.usb_path.clone().unwrap_or_default(),
                fw: rec.fw.clone(),
                led_count: count,
                v2: rec.v2,
                display_name: String::new(),
            });
        }
        cfg.saved_layout = self.strips.lock().await.clone();
        let _ = crate::config::save(&cfg);
        self.pending_led
            .lock()
            .await
            .insert(rec.id.0.clone(), count);
        match crate::lamp::set_lamp_led_count_verified(&rec, count).await {
            Some(acked) if acked == count => {
                let mut reg = self.registry.lock().await;
                let _ = reg.ack_host_led_count(&rec.id.0, acked);
                drop(reg);
                self.pending_led.lock().await.remove(&rec.id.0);
            }
            Some(_) | None => {}
        }
        self.bump_epoch();
        true
    }

    pub async fn save_device_setup(
        &self,
        device_id: &str,
        count: u16,
        strips: Option<Vec<StripDevice>>,
        name: Option<&str>,
    ) -> serde_json::Value {
        if let Some(n) = name {
            let _ = self.set_display_name(device_id, n).await;
        }
        if let Some(mut layout) = strips {
            for strip in layout.iter_mut() {
                if strip.device_id == device_id
                    || strip.device_id.is_empty()
                    || self
                        .registry
                        .lock()
                        .await
                        .get(device_id)
                        .and_then(|r| r.legacy_id.clone())
                        .as_deref()
                        == Some(strip.device_id.as_str())
                {
                    align_strip_to_led_count(strip, count);
                    strip.device_id = device_id.to_string();
                }
            }
            *self.strips.lock().await = layout;
            self.rebuild_lut().await;
            let mut cfg = crate::config::load();
            cfg.saved_layout = self.strips.lock().await.clone();
            let _ = crate::config::save(&cfg);
        }
        let ok = self.set_led_count(device_id, count).await;
        let pending = self.pending_led.lock().await.contains_key(device_id)
            || self
                .registry
                .lock()
                .await
                .get(device_id)
                .map(|r| r.led_count != count)
                .unwrap_or(true);
        let rec = self.registry.lock().await.get(device_id).cloned();
        serde_json::json!({
            "ok": ok,
            "led_count": rec.as_ref().map(|r| r.led_count).unwrap_or(count),
            "pending_sync": pending,
            "device_id": device_id,
        })
    }

    pub async fn set_display_name(&self, device_id: &str, name: &str) -> bool {
        let rec = { self.registry.lock().await.get(device_id).cloned() };
        let Some(rec) = rec else {
            return false;
        };
        let mut cfg = crate::config::load();
        if let Some(saved) = cfg.saved_devices.iter_mut().find(|d| {
            d.id == rec.id.0 || rec.legacy_id.as_deref() == Some(d.id.as_str())
        }) {
            saved.display_name = name.trim().to_string();
            saved.id = rec.id.0.clone();
        } else {
            cfg.saved_devices.push(crate::config::SavedDevice {
                id: rec.id.0.clone(),
                ip: rec.ip.clone().unwrap_or_default(),
                usb_path: rec.usb_path.clone().unwrap_or_default(),
                fw: rec.fw.clone(),
                led_count: rec.led_count,
                v2: rec.v2,
                display_name: name.trim().to_string(),
            });
        }
        crate::config::save(&cfg).is_ok()
    }
}

async fn probe_http_lamp(engine: &Engine, ip: &str) {
    let url = format!("http://{ip}/api/status");
    let client = match reqwest::Client::builder()
        .timeout(std::time::Duration::from_millis(900))
        .build()
    {
        Ok(c) => c,
        Err(_) => return,
    };
    let Ok(resp) = client.get(&url).send().await else {
        return;
    };
    let Ok(v) = resp.json::<serde_json::Value>().await else {
        return;
    };
    if v.get("led_count").is_none() && v.get("rssi").is_none() {
        return;
    }
    let led_count = ambilight_core::sanitize_led_count(
        v.get("led_count")
            .or_else(|| v.get("leds"))
            .and_then(|x| x.as_i64())
            .unwrap_or(0),
    );
    let rssi = v.get("rssi").and_then(|x| x.as_i64()).unwrap_or(0) as i32;
    let id = v
        .get("id")
        .and_then(|x| x.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| format!("ip-{ip}"));
    let legacy_id = v
        .get("legacy_id")
        .or_else(|| v.get("legacy"))
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .or_else(|| ambilight_core::legacy_id_from_v2(&id));
    let fw = v
        .get("fw")
        .and_then(|x| x.as_str())
        .unwrap_or("legacy")
        .to_string();
    let v2 = id.starts_with("al-");
    engine
        .upsert_resolved(ambilight_core::protocol::Beacon {
            id: DeviceId::new(id),
            legacy_id,
            fw,
            led_count,
            ip: ip.to_string(),
            rssi,
            v2,
        })
        .await;
}

#[cfg(test)]
mod setup_tests {
    use super::*;
    use ambilight_core::mapping::{StripDevice, StripSegment};

    #[tokio::test]
    async fn save_device_setup_186_to_106_updates_map_and_count() {
        let engine = Engine::new(true);
        engine
            .upsert_resolved(Beacon {
                id: DeviceId::new("al-d4cbada4"),
                legacy_id: Some("AFCBADA4".into()),
                fw: "2.0.0".into(),
                led_count: 186,
                ip: "10.0.0.8".into(),
                rssi: -40,
                v2: true,
            })
            .await;
        *engine.strips.lock().await = vec![StripDevice {
            device_id: "al-d4cbada4".into(),
            led_count: 186,
            layout: None,
            segments: vec![StripSegment {
                start_led: 0,
                led_count: 186,
                reverse: false,
                anchors: vec![],
                canvas: None,
            }],
        }];
        let snap = engine
            .save_device_setup(
                "al-d4cbada4",
                106,
                Some(vec![StripDevice {
                    device_id: "al-d4cbada4".into(),
                    led_count: 186,
                    layout: None,
                    segments: vec![StripSegment {
                        start_led: 0,
                        led_count: 106,
                        reverse: false,
                        anchors: vec![],
                        canvas: None,
                    }],
                }]),
                None,
            )
            .await;
        assert_eq!(snap["ok"], true);
        let rec = engine
            .registry
            .lock()
            .await
            .get("al-d4cbada4")
            .cloned()
            .unwrap();
        assert_eq!(rec.led_count, 106);
        let strips = engine.strips.lock().await.clone();
        assert_eq!(strips[0].led_count, 106);
        engine
            .upsert_resolved(Beacon {
                id: DeviceId::new("al-d4cbada4"),
                legacy_id: Some("AFCBADA4".into()),
                fw: "2.0.0".into(),
                led_count: 186,
                ip: "10.0.0.8".into(),
                rssi: -40,
                v2: true,
            })
            .await;
        let rec = engine
            .registry
            .lock()
            .await
            .get("al-d4cbada4")
            .cloned()
            .unwrap();
        assert_eq!(rec.led_count, 106);
    }
}

fn fw_tuple(fw: &str) -> (u32, u32, u32) {
    let mut parts = fw.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn prefer_fw(existing: &str, incoming: &str) -> String {
    if incoming.is_empty() {
        return existing.to_string();
    }
    if existing.is_empty() || fw_tuple(incoming) >= fw_tuple(existing) {
        incoming.to_string()
    } else {
        existing.to_string()
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
