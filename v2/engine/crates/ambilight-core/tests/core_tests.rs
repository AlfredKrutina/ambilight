use ambilight_core::detector::{ActivityDetector, ActivityMode, DetectorInput};
use ambilight_core::ha::{HaHandoff, HomeState};
use ambilight_core::device::{DeviceRegistry, TransportKind};
use ambilight_core::governor::{Governor, GovernorMode, GovernorSample};
use ambilight_core::legacy::{legacy_ota_fits, ota_http_payload, LEGACY_OTA_SLOT_BYTES};
use ambilight_core::mapping::{
    build_sampling_lut, default_corner_leds, AnchorPoint, CornerAnchor, MonitorInfo, Rotation,
    StripDevice, StripLayout, StripSegment,
};
use ambilight_core::protocol::{
    ids_same_board, parse_beacon, parse_legacy_pong, sanitize_led_count,
};
use ambilight_core::overlay_geom::{
    overlay_draws_corner_crosses, overlay_draws_grid, overlay_edges, OverlayMonitorGeom,
};
use ambilight_core::owner::{LeaseOwner, OwnerLease};
use ambilight_core::scan::{ScanMargins, SideMargin};
use ambilight_core::seq::SeqGate;
use ambilight_core::calibration::{
    bypass_brightness_gamma, calib_stream_flags, corner_frame, count_step_frame, single_led_frame,
    strip_len_for_preview, uses_calib_single, CORNER_COLOR,
};
use ambilight_core::stream::{
    cobs_decode, cobs_encode, cobs_resync_latest, conceal_phase, crc16, decode_frame, encode_frame,
    decode_frame as decode_stream, encode_transport, encode_transport_mode, expand_frame_rgb, fragment_rgb,
    half_res_expand, seq_is_newer, ConcealPhase, DecodeError, FragmentAssembler, StreamFrame,
    FLAG_CALIB_SINGLE, FLAG_DELTA_RLE, FLAG_FULL, FLAG_HALF_RES, FLAG_RAW_LOW_LATENCY,
    FLAG_STATIC_HOLD,
};

fn mon(id: &str, x: i32, w: i32, h: i32, dpi: f32, rot: Rotation, on: bool) -> MonitorInfo {
    MonitorInfo {
        monitor_stable_id: id.into(),
        logical_x: x,
        logical_y: 0,
        logical_w: w,
        logical_h: h,
        physical_w_mm: w as f32 * 0.25,
        physical_h_mm: h as f32 * 0.25,
        dpi_scale: dpi,
        rotation: rot,
        connected: on,
    }
}

#[test]
fn device_id_dedup_and_dhcp_remap() {
    let mut reg = DeviceRegistry::default();
    let b1 = parse_beacon("ALV2|al-aabbccdd|AFAABBCC|2.0.0|60|10.0.0.5|-42").unwrap();
    let b2 = parse_beacon("ALV2|al-aabbccdd|AFAABBCC|2.0.0|60|10.0.0.9|-40").unwrap();
    reg.upsert_beacon(b1, 1, TransportKind::Wifi);
    reg.upsert_beacon(b2, 2, TransportKind::Wifi);
    assert_eq!(reg.len(), 1);
    assert_eq!(reg.get("al-aabbccdd").unwrap().ip.as_deref(), Some("10.0.0.9"));
}

#[test]
fn usb_priority_and_unplug_falls_back_to_wifi() {
    let mut reg = DeviceRegistry::default();
    let b = parse_beacon("ALV2|al-11223344|AF223344|2.0.0|12|10.0.0.8|-50").unwrap();
    reg.upsert_beacon(b, 1, TransportKind::Wifi);
    reg.attach_usb(ambilight_core::DeviceId::new("al-11223344"), "COM7".into(), 2);
    assert_eq!(reg.get("al-11223344").unwrap().transport, TransportKind::Usb);
    reg.detach_usb("COM7");
    assert_eq!(reg.get("al-11223344").unwrap().transport, TransportKind::Wifi);
}

#[test]
fn seq_drops_older() {
    let mut g = SeqGate::default();
    assert!(g.accept(1));
    assert!(g.accept(2));
    assert!(!g.accept(1));
    assert!(g.accept(2));
    assert!(g.accept(0));
}

#[test]
fn lut_respects_dpi_and_size() {
    let monitors = vec![mon("m1", 0, 1920, 1080, 1.5, Rotation::Deg0, true)];
    let strips = vec![StripDevice {
        device_id: "al-1".into(),
        led_count: 5,
        layout: None,
        segments: vec![StripSegment {
            start_led: 0,
            led_count: 5,
            reverse: false,
            anchors: vec![
                AnchorPoint {
                    led_index: 0,
                    monitor_stable_id: "m1".into(),
                    u: 0.0,
                    v: 0.0,
                    sample_depth: 0.1,
                },
                AnchorPoint {
                    led_index: 4,
                    monitor_stable_id: "m1".into(),
                    u: 1.0,
                    v: 0.0,
                    sample_depth: 0.1,
                },
            ],
            canvas: None,
        }],
    }];
    let lut = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut.leds.len(), 5);
    assert_eq!(lut.leds[0].taps[0].monitor_stable_id, "m1");
    assert!(lut.leds[0].taps[0].px < 400);
}

#[test]
fn lut_rotation_changes_pixel() {
    let a = vec![mon("m1", 0, 1000, 500, 1.0, Rotation::Deg0, true)];
    let b = vec![mon("m1", 0, 1000, 500, 1.0, Rotation::Deg90, true)];
    let strip = | | StripDevice {
        device_id: "al-1".into(),
        led_count: 1,
        layout: None,
        segments: vec![StripSegment {
            start_led: 0,
            led_count: 1,
            reverse: false,
            anchors: vec![AnchorPoint {
                led_index: 0,
                monitor_stable_id: "m1".into(),
                u: 0.0,
                v: 0.2,
                sample_depth: 0.05,
            }],
            canvas: None,
        }],
    };
    let la = build_sampling_lut(&a, &[strip()]);
    let lb = build_sampling_lut(&b, &[strip()]);
    assert_ne!(
        (la.leds[0].taps[0].px, la.leds[0].taps[0].py),
        (lb.leds[0].taps[0].px, lb.leds[0].taps[0].py)
    );
}

#[test]
fn two_monitor_bridge_and_unplug_fallback() {
    let mut monitors = vec![
        mon("left", 0, 1920, 1080, 1.0, Rotation::Deg0, true),
        mon("right", 1920, 1280, 1024, 1.25, Rotation::Deg0, true),
    ];
    let strips = vec![StripDevice {
        device_id: "al-bridge".into(),
        led_count: 12,
        layout: None,
        segments: vec![StripSegment {
            start_led: 0,
            led_count: 12,
            reverse: false,
            anchors: vec![
                AnchorPoint {
                    led_index: 0,
                    monitor_stable_id: "left".into(),
                    u: 1.0,
                    v: 0.5,
                    sample_depth: 0.08,
                },
                AnchorPoint {
                    led_index: 11,
                    monitor_stable_id: "right".into(),
                    u: 0.0,
                    v: 0.5,
                    sample_depth: 0.08,
                },
            ],
            canvas: None,
        }],
    }];
    let lut = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut.leds[0].taps[0].monitor_stable_id, "left");
    assert_eq!(lut.leds[11].taps[0].monitor_stable_id, "right");

    monitors[1].connected = false;
    let lut2 = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut2.leds[11].taps[0].monitor_stable_id, "left");
    assert!(lut2.leds[11].fallback_ambient);

    monitors[1].connected = true;
    let lut3 = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut3.leds[11].taps[0].monitor_stable_id, "right");
    assert!(!lut3.leds[11].fallback_ambient);
}

#[test]
fn detector_hysteresis() {
    let mut d = ActivityDetector::with_hold_ms(6500);
    let mut input = DetectorInput {
        fullscreen: true,
        d3d_exclusive: true,
        now_ms: 0,
        ..Default::default()
    };
    assert_eq!(d.update(&input), ActivityMode::Desktop);
    input.now_ms = 3000;
    assert_eq!(d.update(&input), ActivityMode::Desktop);
    input.now_ms = 7000;
    assert_eq!(d.update(&input), ActivityMode::Gaming);

    d.set_manual(Some(ActivityMode::Movie));
    assert!(d.auto_paused());
    input.now_ms = 20000;
    input.fullscreen = false;
    input.d3d_exclusive = false;
    assert_eq!(d.update(&input), ActivityMode::Movie);
    d.set_manual(None);
}

#[test]
fn detector_music_silence_does_not_flip_idle() {
    let mut d = ActivityDetector::with_hold_ms(6500);
    let mut input = DetectorInput {
        smtc_playing: true,
        wasapi_peak: 0.2,
        allow_auto_music: true,
        now_ms: 0,
        ..Default::default()
    };
    assert_eq!(d.update(&input), ActivityMode::Desktop);
    input.now_ms = 7000;
    assert_eq!(d.update(&input), ActivityMode::Music);

    input.wasapi_peak = 0.0;
    input.now_ms = 8000;
    assert_eq!(d.update(&input), ActivityMode::Music);
    input.now_ms = 9000;
    assert_eq!(d.update(&input), ActivityMode::Music);

    input.wasapi_peak = 0.2;
    input.now_ms = 9500;
    assert_eq!(d.update(&input), ActivityMode::Music);
}

#[test]
fn led_count_validation_bounds() {
    assert_eq!(sanitize_led_count(0), 0);
    assert_eq!(sanitize_led_count(2000), 0);
    assert_eq!(sanitize_led_count(-5), 0);
    assert_eq!(sanitize_led_count(120), 120);
    let b = parse_legacy_pong("ESP32_PONG|c0bc88|Ambilight_88|2000|2.2|0|0|1", "10.0.0.2").unwrap();
    assert_eq!(b.led_count, 0);
    let v2 = parse_beacon("ALV2|al-d4cbada4|AFCBADA4|2.0.0|0|10.0.0.3|-40").unwrap();
    assert_eq!(v2.led_count, 0);
}

#[test]
fn identity_merge_usb_wifi_legacy_aliases() {
    assert!(ids_same_board("al-d4cbada4", "AFCBADA4"));
    assert!(ids_same_board("AFC0BC88", "al-99c0bc88"));
    let mut reg = DeviceRegistry::default();
    let wifi = parse_legacy_pong("ESP32_PONG|cbada4|Ambilight_a4|60|2.2|0|0|1", "10.0.0.8").unwrap();
    reg.upsert_beacon(wifi, 1, TransportKind::Wifi);
    let usb = parse_beacon("ALV2|al-d4cbada4|AFCBADA4|2.0.0|120|10.0.0.8|-41").unwrap();
    reg.upsert_beacon(usb, 2, TransportKind::Wifi);
    reg.attach_usb(ambilight_core::DeviceId::new("al-d4cbada4"), "COM5".into(), 3);
    assert_eq!(reg.len(), 1);
    let rec = reg.get("al-d4cbada4").unwrap();
    assert_eq!(rec.id.0, "al-d4cbada4");
    assert_eq!(rec.legacy_id.as_deref(), Some("AFCBADA4"));
    assert_eq!(rec.transport, TransportKind::Usb);
    assert_eq!(rec.led_count, 120);
}

#[test]
fn host_led_count_survives_stale_firmware_beacon() {
    let mut reg = DeviceRegistry::default();
    let b = parse_beacon("ALV2|al-d4cbada4|AFCBADA4|2.0.0|186|10.0.0.8|-40").unwrap();
    reg.upsert_beacon(b, 1, TransportKind::Wifi);
    assert_eq!(reg.get("al-d4cbada4").unwrap().led_count, 186);
    assert!(reg.set_led_count("al-d4cbada4", 106));
    assert_eq!(reg.get("al-d4cbada4").unwrap().led_count, 106);
    let stale = parse_beacon("ALV2|al-d4cbada4|AFCBADA4|2.0.0|186|10.0.0.8|-40").unwrap();
    reg.upsert_beacon(stale, 2, TransportKind::Wifi);
    assert_eq!(reg.get("al-d4cbada4").unwrap().led_count, 106);
    assert_eq!(reg.host_led_locked("al-d4cbada4"), Some(106));
    assert!(!reg.ack_host_led_count("al-d4cbada4", 186));
    assert!(reg.ack_host_led_count("al-d4cbada4", 106));
}

#[test]
fn governor_transitions() {
    let mut g = Governor::default();
    let easy = GovernorSample {
        engine_cpu_pct: 3.0,
        engine_ram_mb: 40.0,
        capture_ms: 3.0,
        dropped_frames: 0,
        pc_cpu_pct: 20.0,
        on_battery: false,
    };
    assert_eq!(g.update(&easy), GovernorMode::Full);
    assert_eq!(g.target_hz(), 40);
    let hot = GovernorSample {
        engine_cpu_pct: 25.0,
        pc_cpu_pct: 90.0,
        on_battery: true,
        ..easy.clone()
    };
    assert_eq!(g.update(&hot), GovernorMode::Eco);
    assert!(g.edge_bands_only());
    g.force(Some(GovernorMode::Balanced));
    assert_eq!(g.update(&easy), GovernorMode::Balanced);
}

#[test]
fn legacy_pong_and_ota_plan() {
    let b = parse_legacy_pong("ESP32_PONG|1a2b3c|Ambilight_3c|60|1.13.0|0|0|1", "192.168.1.4")
        .unwrap();
    assert_eq!(b.id.0, "AF1A2B3C");
    assert!(!b.v2);
    let legacy22 = parse_legacy_pong("ESP32_PONG|c0bc88|Ambilight_88|60|2.2|0|0|1", "10.0.0.2")
        .unwrap();
    assert!(legacy22.v2);
    let plan = legacy_ota_fits(1_137_808);
    assert!(plan.fits);
    assert!(!legacy_ota_fits(LEGACY_OTA_SLOT_BYTES + 1).fits);
    assert!(ota_http_payload("http://192.168.1.2:8080/ambilight_v2.bin").is_some());
    assert!(ota_http_payload("ftp://x").is_none());
}

#[test]
fn ha_sleep_does_not_overwrite_last_home() {
    let mut h = HaHandoff::default();
    h.apply_ha_command(HomeState {
        power: true,
        bri: 55,
        r: 10,
        g: 20,
        b: 30,
    });
    h.on_pc_sleep();
    h.apply_ha_command(HomeState {
        power: false,
        bri: 0,
        r: 0,
        g: 0,
        b: 0,
    });
    assert_eq!(h.last_home_state.bri, 55);
    assert!(!h.last_home_state.power || h.last_home_state.bri == 55);
    let wake = h.on_pc_wake();
    assert!(!wake.power);
}

#[test]
fn ha_sleep_restore_uses_ha_or_full_off() {
    let mut h = HaHandoff::default();
    assert_eq!(h.sleep_restore_state(), HomeState::off());
    h.mark_online();
    assert_eq!(h.sleep_restore_state(), HomeState::off());
    h.apply_ha_command(HomeState {
        power: true,
        bri: 55,
        r: 10,
        g: 20,
        b: 30,
    });
    let restored = h.sleep_restore_state();
    assert!(restored.power);
    assert_eq!(restored.bri, 55);
    assert_eq!((restored.r, restored.g, restored.b), (10, 20, 30));
    h.apply_ha_command(HomeState {
        power: false,
        bri: 55,
        r: 10,
        g: 20,
        b: 30,
    });
    assert_eq!(h.sleep_restore_state(), HomeState::off());
    h.mark_offline();
    h.apply_ha_command(HomeState {
        power: true,
        bri: 80,
        r: 1,
        g: 2,
        b: 3,
    });
    assert_eq!(h.sleep_restore_state(), HomeState::off());
}

#[test]
fn ha_sleep_saves_engine_power_for_wake() {
    let mut h = HaHandoff::default();
    h.begin_sleep(true, 70);
    assert!(h.sleeping());
    h.begin_sleep(false, 10);
    assert_eq!(h.saved_engine_power(), (true, 70));
    let _ = h.on_pc_wake();
    assert!(!h.sleeping());
}

#[test]
fn ha_off_and_manual_override() {
    let mut h = HaHandoff::default();
    h.apply_ha_command(HomeState {
        power: false,
        bri: 40,
        r: 1,
        g: 2,
        b: 3,
    });
    assert!(!h.last_home_state.power);
    h.set_manual_override(true);
    h.apply_ha_command(HomeState {
        power: true,
        bri: 90,
        r: 9,
        g: 9,
        b: 9,
    });
    assert_eq!(h.last_home_state.bri, 40);
}

#[test]
fn owner_lease_wizard_blocks_stream_and_auto() {
    let mut lease = OwnerLease::default();
    assert!(lease.acquire(LeaseOwner::Wizard, 50));
    assert!(!lease.stream_allowed());
    assert!(!lease.auto_allowed());
    assert!(!lease.acquire(LeaseOwner::Manual, 60));
    lease.release(LeaseOwner::Wizard, LeaseOwner::Auto);
    assert_eq!(lease.active(), LeaseOwner::Auto);
}

#[test]
fn calibration_single_led_holds_static_bypasses_bri_and_releases_lease() {
    let flags_old = calib_stream_flags("2.1.0");
    assert_eq!(flags_old & FLAG_STATIC_HOLD, FLAG_STATIC_HOLD);
    assert_eq!(flags_old & FLAG_CALIB_SINGLE, 0);
    assert_eq!(flags_old & FLAG_RAW_LOW_LATENCY, FLAG_RAW_LOW_LATENCY);
    assert!(!uses_calib_single("2.1.0"));

    let flags_new = calib_stream_flags("2.2.0");
    assert_eq!(flags_new & FLAG_STATIC_HOLD, FLAG_STATIC_HOLD);
    assert_eq!(flags_new & FLAG_CALIB_SINGLE, FLAG_CALIB_SINGLE);
    assert!(uses_calib_single("2.2.0"));

    let strip = strip_len_for_preview(1, 106);
    assert_eq!(strip, 106);
    let frame = single_led_frame(strip, 0, [255, 255, 255]);
    assert_eq!(frame.len(), 106);
    assert_eq!(frame[0], [255, 255, 255]);
    assert!(frame[1..].iter().all(|p| *p == [0, 0, 0]));

    let dimmed_global = [102u8, 102, 102];
    let bypassed = bypass_brightness_gamma(&frame);
    assert_eq!(bypassed[0], [255, 255, 255]);
    assert_ne!(bypassed[0], dimmed_global);

    let count = count_step_frame(106, 42);
    assert_eq!(count[41], [255, 255, 255]);
    assert_eq!(count.iter().filter(|p| **p != [0, 0, 0]).count(), 1);

    let corner = corner_frame(106, 10, false);
    assert_eq!(corner[10], CORNER_COLOR);
    assert_eq!(corner[9], [13, 13, 13]);
    assert_eq!(corner[11], [13, 13, 13]);
    assert_eq!(corner[0], [0, 0, 0]);

    let mut lease = OwnerLease::default();
    lease.acquire(LeaseOwner::Manual, 0);
    lease.acquire(LeaseOwner::Wizard, 10);
    assert!(!lease.stream_allowed());
    lease.release(LeaseOwner::Wizard, LeaseOwner::Manual);
    assert_eq!(lease.active(), LeaseOwner::Manual);
    assert!(lease.stream_allowed());
}

#[test]
fn owner_lease_manual_pauses_auto() {
    let mut lease = OwnerLease::default();
    assert!(lease.acquire(LeaseOwner::Manual, 1));
    assert!(!lease.auto_allowed());
    assert!(!lease.allows(LeaseOwner::Auto));
    assert!(!lease.acquire(LeaseOwner::Stream, 2));
}

#[test]
fn conceal_age_transitions_and_static_hold() {
    assert_eq!(conceal_phase(0, false), ConcealPhase::Track);
    assert_eq!(conceal_phase(150, false), ConcealPhase::Track);
    assert_eq!(conceal_phase(151, false), ConcealPhase::Hold);
    assert_eq!(conceal_phase(1500, false), ConcealPhase::Hold);
    assert_eq!(conceal_phase(5000, false), ConcealPhase::Hold);
    assert_eq!(conceal_phase(5001, false), ConcealPhase::Fade);
    assert_eq!(conceal_phase(8000, false), ConcealPhase::Fade);
    assert_eq!(conceal_phase(5000, true), ConcealPhase::Hold);
}

#[test]
fn drop_old_seq_and_bad_crc() {
    assert!(seq_is_newer(11, 10, true));
    assert!(!seq_is_newer(10, 10, true));
    assert!(!seq_is_newer(9, 10, true));
    assert!(seq_is_newer(1, 65530, true));
    let frame = StreamFrame {
        flags: 0,
        seq: 7,
        led_count: 1,
        offset: 0,
        rgb: vec![1, 2, 3],
    };
    let mut raw = encode_frame(&frame);
    assert!(decode_frame(&raw).is_ok());
    raw[12] ^= 0x5A;
    assert_eq!(decode_frame(&raw), Err(DecodeError::BadCrc));
    let _ = crc16(&raw);
}

#[test]
fn cobs_roundtrip_corrupt_middle_and_resync() {
    let good = encode_frame(&StreamFrame {
        flags: FLAG_STATIC_HOLD,
        seq: 3,
        led_count: 1,
        offset: 0,
        rgb: vec![9, 8, 7],
    });
    let later = encode_frame(&StreamFrame {
        flags: 0,
        seq: 4,
        led_count: 1,
        offset: 0,
        rgb: vec![1, 1, 1],
    });
    let mut enc = cobs_encode(&good);
    let mid = enc.len() / 2;
    enc[mid] ^= 0xFF;
    let mut stream = enc;
    stream.extend_from_slice(&cobs_encode(&later));
    let recovered = cobs_resync_latest(&stream).expect("resync to later frame");
    assert_eq!(recovered.seq, 4);
    assert_eq!(cobs_decode(&cobs_encode(&good)).unwrap(), good);
}

#[test]
fn atomic_fragmented_frame_apply() {
    let rgb = vec![[1, 2, 3], [4, 5, 6], [7, 8, 9]];
    let parts = fragment_rgb(9, 0, &rgb);
    assert_eq!(parts.len(), 1);
    let mut many = Vec::new();
    for i in 0..500u16 {
        many.push([(i & 0xFF) as u8, 2, 3]);
    }
    let frags = fragment_rgb(12, 0, &many);
    assert!(frags.len() >= 2);
    let mut asm = FragmentAssembler::default();
    let first = decode_frame(&frags[0]).unwrap();
    assert!(asm.push(first).is_none());
    let mut done = None;
    for frag in frags.iter().skip(1) {
        done = asm.push(decode_frame(frag).unwrap());
    }
    let (_flags, count, buf) = done.expect("complete after last fragment");
    assert_eq!(count, 500);
    assert_eq!(&buf[0..3], &[0, 2, 3]);
    assert_eq!(&buf[3..6], &[1, 2, 3]);
}

#[test]
fn unlimited_strips_lut() {
    let monitors = vec![mon("m1", 0, 800, 600, 1.0, Rotation::Deg0, true)];
    let mut strips = Vec::new();
    for i in 0..12 {
        strips.push(StripDevice {
            device_id: format!("al-{i:08x}"),
            led_count: 1,
            layout: None,
            segments: vec![StripSegment {
                start_led: 0,
                led_count: 1,
                reverse: false,
                anchors: vec![AnchorPoint {
                    led_index: 0,
                    monitor_stable_id: "m1".into(),
                    u: 0.5,
                    v: 0.0,
                    sample_depth: 0.1,
                }],
                canvas: None,
            }],
        });
    }
    let lut = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut.leds.len(), 1);
}

fn mon_wh(id: &str, w: i32, h: i32) -> MonitorInfo {
    MonitorInfo {
        monitor_stable_id: id.into(),
        logical_x: 0,
        logical_y: 0,
        logical_w: w,
        logical_h: h,
        physical_w_mm: w as f32 * 0.25,
        physical_h_mm: h as f32 * 0.25,
        dpi_scale: 1.0,
        rotation: Rotation::Deg0,
        connected: true,
    }
}

#[test]
fn default_corners_follow_aspect_not_quarters() {
    let m169 = mon_wh("a", 1920, 1080);
    let m219 = mon_wh("b", 2560, 1080);
    let m916 = mon_wh("c", 1080, 1920);
    let a = default_corner_leds(106, "ring", &m169);
    let b = default_corner_leds(106, "ring", &m219);
    let c = default_corner_leds(106, "ring", &m916);
    let span = |l: &StripLayout, i: usize| {
        let a = l.corners[i].led_index;
        let b = l.corners[i + 1].led_index;
        b.saturating_sub(a)
    };
    assert_ne!(span(&a, 0), 26, "16:9 top must not be 25%");
    assert!(span(&b, 0) > span(&b, 1), "21:9 top longer than side");
    assert!(span(&c, 1) > span(&c, 0), "9:16 side longer than top");
    let q = 106 / 4;
    assert!(!(span(&a, 0) == q && span(&a, 1) == q && span(&a, 2) == q));
}

#[test]
fn sampling_lut_uses_corner_anchors_and_gap() {
    let monitors = vec![mon_wh("left", 1920, 1080), {
        let mut m = mon_wh("right", 1920, 1080);
        m.logical_x = 1920;
        m
    }];
    let layout = StripLayout {
        shape: "bridge".into(),
        clockwise: true,
        start_corner: "tl".into(),
        start_led: 0,
        corner_1_led: 20,
        corner_2_led: 40,
        corner_3_led: 50,
        end_led: 79,
        gap_leds: 4,
        monitor_ids: vec!["left".into(), "right".into()],
        corners: vec![
            CornerAnchor {
                led_index: 0,
                monitor_stable_id: "left".into(),
                corner: "tl".into(),
                u: 0.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 20,
                monitor_stable_id: "left".into(),
                corner: "tr".into(),
                u: 1.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 40,
                monitor_stable_id: "left".into(),
                corner: "br".into(),
                u: 1.0,
                v: 1.0,
            },
            CornerAnchor {
                led_index: 50,
                monitor_stable_id: "right".into(),
                corner: "tl".into(),
                u: 0.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 79,
                monitor_stable_id: "right".into(),
                corner: "bl".into(),
                u: 0.0,
                v: 1.0,
            },
        ],
    };
    let strips = vec![StripDevice {
        device_id: "al-gap".into(),
        led_count: 80,
        layout: Some(layout),
        segments: vec![],
    }];
    let lut = build_sampling_lut(&monitors, &strips);
    assert_eq!(lut.leds[10].taps[0].monitor_stable_id, "left");
    assert!(lut.leds[42].taps.is_empty(), "gap_leds must be a dead zone");
    assert!(lut.leds[42].fallback_ambient);
    assert_eq!(lut.leds[60].taps[0].monitor_stable_id, "right");
}

#[test]
fn scan_margins_clamp_and_independent_monitors() {
    use ambilight_core::mapping::build_sampling_lut_ex;
    use ambilight_core::scan::{clamp_margins, ScanMargins, SideMargin};
    use std::collections::HashMap;

    let mut bad = ScanMargins {
        top: SideMargin {
            offset_pct: 40.0,
            depth_pct: 30.0,
        },
        right: SideMargin {
            offset_pct: 10.0,
            depth_pct: 20.0,
        },
        bottom: SideMargin {
            offset_pct: 40.0,
            depth_pct: 30.0,
        },
        left: SideMargin {
            offset_pct: 10.0,
            depth_pct: 20.0,
        },
    };
    clamp_margins(&mut bad);
    assert!(bad.top.offset_pct + bad.top.depth_pct <= 50.0 + 0.01);
    assert!(
        bad.top.offset_pct + bad.top.depth_pct + bad.bottom.offset_pct + bad.bottom.depth_pct
            <= 100.0 + 0.01
    );
    assert!(bad.top.depth_pct >= 1.0 && bad.bottom.depth_pct >= 1.0);

    let mut left = mon_wh("left", 1920, 1080);
    left.logical_x = -2560;
    let right = mon_wh("right", 2560, 1440);
    let monitors = vec![left, right];
    let layout = StripLayout {
        shape: "bridge".into(),
        clockwise: true,
        start_corner: "tl".into(),
        start_led: 0,
        corner_1_led: 20,
        corner_2_led: 40,
        corner_3_led: 50,
        end_led: 79,
        gap_leds: 4,
        monitor_ids: vec!["left".into(), "right".into()],
        corners: vec![
            CornerAnchor {
                led_index: 0,
                monitor_stable_id: "left".into(),
                corner: "tl".into(),
                u: 0.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 20,
                monitor_stable_id: "left".into(),
                corner: "tr".into(),
                u: 1.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 40,
                monitor_stable_id: "left".into(),
                corner: "br".into(),
                u: 1.0,
                v: 1.0,
            },
            CornerAnchor {
                led_index: 50,
                monitor_stable_id: "right".into(),
                corner: "tl".into(),
                u: 0.0,
                v: 0.0,
            },
            CornerAnchor {
                led_index: 79,
                monitor_stable_id: "right".into(),
                corner: "bl".into(),
                u: 0.0,
                v: 1.0,
            },
        ],
    };
    let strips = vec![StripDevice {
        device_id: "al-gap".into(),
        led_count: 80,
        layout: Some(layout),
        segments: vec![],
    }];
    let mut margins = HashMap::new();
    margins.insert(
        "left".into(),
        ScanMargins {
            top: SideMargin {
                offset_pct: 4.0,
                depth_pct: 8.0,
            },
            ..ScanMargins::default()
        },
    );
    margins.insert(
        "right".into(),
        ScanMargins {
            left: SideMargin {
                offset_pct: 12.0,
                depth_pct: 10.0,
            },
            top: SideMargin {
                offset_pct: 12.0,
                depth_pct: 10.0,
            },
            ..ScanMargins::default()
        },
    );
    let lut = build_sampling_lut_ex(
        &monitors,
        &strips,
        &margins,
        false,
        ambilight_core::scan::LetterboxPct::default(),
    );
    let left_top = lut.leds[10].rect.as_ref().unwrap();
    // Bridge CW: LED 50 is tl of the right monitor, LED 79 is bl, so LED 60 is the LEFT edge.
    let right_left = lut.leds[60].rect.as_ref().unwrap();
    assert_eq!(left_top.monitor_stable_id, "left");
    assert_eq!(right_left.monitor_stable_id, "right");
    assert_eq!(left_top.y, ((4.0 / 100.0) * 1080.0_f32).round() as u32);
    assert_eq!(right_left.x, ((12.0 / 100.0) * 2560.0_f32).round() as u32);
    assert_eq!(right_left.w, ((10.0 / 100.0) * 2560.0_f32).round() as u32);
    assert!(right_left.y + right_left.h <= 1440);
    assert!(lut.leds[42].rect.is_none());

    margins.get_mut("right").unwrap().left.offset_pct = 20.0;
    margins.get_mut("right").unwrap().top.offset_pct = 20.0;
    let lut_b = build_sampling_lut_ex(
        &monitors,
        &strips,
        &margins,
        false,
        ambilight_core::scan::LetterboxPct::default(),
    );
    assert_eq!(lut_b.leds[10].rect.as_ref().unwrap().y, left_top.y);
    assert_eq!(
        lut_b.leds[60].rect.as_ref().unwrap().x,
        ((20.0 / 100.0) * 2560.0_f32).round() as u32
    );
    assert_ne!(lut_b.leds[60].rect.as_ref().unwrap().x, right_left.x);
}

#[test]
fn top_offset_moves_only_top_rects_cw_ccw_no_gaps() {
    use ambilight_core::mapping::build_sampling_lut_ex;
    use ambilight_core::scan::{LetterboxPct, ScanMargins, SideMargin};
    use std::collections::HashMap;

    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let layout = |cw: bool| StripLayout {
        shape: "ring".into(),
        clockwise: cw,
        start_corner: "tl".into(),
        start_led: 0,
        corner_1_led: 34,
        corner_2_led: 53,
        corner_3_led: 87,
        end_led: 105,
        gap_leds: 0,
        monitor_ids: vec!["m1".into()],
        corners: if cw {
            vec![
                CornerAnchor { led_index: 0, monitor_stable_id: "m1".into(), corner: "tl".into(), u: 0.0, v: 0.0 },
                CornerAnchor { led_index: 34, monitor_stable_id: "m1".into(), corner: "tr".into(), u: 1.0, v: 0.0 },
                CornerAnchor { led_index: 53, monitor_stable_id: "m1".into(), corner: "br".into(), u: 1.0, v: 1.0 },
                CornerAnchor { led_index: 87, monitor_stable_id: "m1".into(), corner: "bl".into(), u: 0.0, v: 1.0 },
            ]
        } else {
            vec![
                CornerAnchor { led_index: 0, monitor_stable_id: "m1".into(), corner: "tl".into(), u: 0.0, v: 0.0 },
                CornerAnchor { led_index: 19, monitor_stable_id: "m1".into(), corner: "bl".into(), u: 0.0, v: 1.0 },
                CornerAnchor { led_index: 53, monitor_stable_id: "m1".into(), corner: "br".into(), u: 1.0, v: 1.0 },
                CornerAnchor { led_index: 72, monitor_stable_id: "m1".into(), corner: "tr".into(), u: 1.0, v: 0.0 },
            ]
        },
    };
    let strips = |cw: bool| {
        vec![StripDevice {
            device_id: "al-1".into(),
            led_count: 106,
            layout: Some(layout(cw)),
            segments: vec![],
        }]
    };
    let mut margins = HashMap::new();
    margins.insert("m1".into(), ScanMargins::default());
    let base = build_sampling_lut_ex(&monitors, &strips(true), &margins, false, LetterboxPct::default());
    margins.get_mut("m1").unwrap().top = SideMargin {
        offset_pct: 10.0,
        depth_pct: 8.0,
    };
    let moved = build_sampling_lut_ex(&monitors, &strips(true), &margins, false, LetterboxPct::default());
    for i in 0..34 {
        let a = base.leds[i].rect.as_ref().unwrap();
        let b = moved.leds[i].rect.as_ref().unwrap();
        assert_ne!(a.y, b.y, "top LED {i} must move");
        assert!(b.x + b.w <= 1920 && b.y + b.h <= 1080);
        if i + 1 < 34 {
            let n = moved.leds[i + 1].rect.as_ref().unwrap();
            assert_eq!(b.x + b.w, n.x, "no gap between top LEDs");
        }
    }
    for i in 34..53 {
        assert_eq!(
            base.leds[i].rect.as_ref().unwrap().x,
            moved.leds[i].rect.as_ref().unwrap().x,
            "right edge must stay"
        );
    }
    let ccw = build_sampling_lut_ex(&monitors, &strips(false), &margins, false, LetterboxPct::default());
    let top_ccw: Vec<_> = (72..105)
        .map(|i| ccw.leds[i].rect.as_ref().unwrap().clone())
        .collect();
    assert!(!top_ccw.is_empty());
    assert!(top_ccw[0].x > top_ccw[top_ccw.len() - 1].x, "CCW top runs right to left");
}

#[test]
fn cinema_manual_offset_survives_letterbox_toggle() {
    use ambilight_core::mapping::build_sampling_lut_ex;
    use ambilight_core::scan::{effective_margins, LetterboxPct, ScanMargins, SideMargin};
    use std::collections::HashMap;

    let user = ScanMargins {
        top: SideMargin {
            offset_pct: 6.0,
            depth_pct: 8.0,
        },
        ..ScanMargins::default()
    };
    let off = effective_margins(user, false, LetterboxPct { top: 12.0, ..LetterboxPct::default() });
    assert!((off.top.offset_pct - 6.0).abs() < 0.01, "Neutral/Gaming ignore letterbox");
    let on_small = effective_margins(user, true, LetterboxPct { top: 3.0, ..LetterboxPct::default() });
    assert!((on_small.top.offset_pct - 6.0).abs() < 0.01, "manual 6% wins over smaller letterbox");
    let on_big = effective_margins(user, true, LetterboxPct { top: 12.0, ..LetterboxPct::default() });
    assert!((on_big.top.offset_pct - 12.0).abs() < 0.01);
    let back = effective_margins(user, true, LetterboxPct::default());
    assert!((back.top.offset_pct - 6.0).abs() < 0.01, "user offset is never erased");

    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let layout = StripLayout {
        shape: "edge".into(),
        clockwise: true,
        start_corner: "tl".into(),
        start_led: 0,
        corner_1_led: 33,
        corner_2_led: 33,
        corner_3_led: 33,
        end_led: 33,
        gap_leds: 0,
        monitor_ids: vec!["m1".into()],
        corners: vec![
            CornerAnchor { led_index: 0, monitor_stable_id: "m1".into(), corner: "tl".into(), u: 0.0, v: 0.0 },
            CornerAnchor { led_index: 33, monitor_stable_id: "m1".into(), corner: "tr".into(), u: 1.0, v: 0.0 },
        ],
    };
    let strips = vec![StripDevice {
        device_id: "al-1".into(),
        led_count: 34,
        layout: Some(layout),
        segments: vec![],
    }];
    let mut margins = HashMap::new();
    margins.insert("m1".into(), user);
    let lut = build_sampling_lut_ex(
        &monitors,
        &strips,
        &margins,
        true,
        LetterboxPct::default(),
    );
    let y = lut.leds[0].rect.as_ref().unwrap().y;
    assert_eq!(y, ((6.0 / 100.0) * 1080.0_f32).round() as u32);
}

#[test]
fn overlay_geometry_outer_inner_negative_coords_mixed_dpi() {
    let margins = ScanMargins {
        top: SideMargin {
            offset_pct: 10.0,
            depth_pct: 8.0,
        },
        right: SideMargin {
            offset_pct: 5.0,
            depth_pct: 10.0,
        },
        bottom: SideMargin {
            offset_pct: 10.0,
            depth_pct: 8.0,
        },
        left: SideMargin {
            offset_pct: 5.0,
            depth_pct: 10.0,
        },
    };
    let left = OverlayMonitorGeom {
        x: -1920,
        y: 0,
        w: 1920,
        h: 1080,
    };
    let edges = overlay_edges(left, margins, 1.25);
    assert_eq!(edges.monitor.x, -1920);
    assert_eq!(edges.top.outer, 108);
    assert_eq!(edges.top.inner, 194);
    assert_eq!(edges.left.outer, -1920 + 96);
    assert_eq!(edges.left.inner, -1920 + 96 + 192);
    assert_eq!(edges.right.outer, -96);
    assert!(edges.top.inner > edges.top.outer);
    assert!(edges.bottom.inner < edges.bottom.outer);

    let hidpi = OverlayMonitorGeom {
        x: 0,
        y: -200,
        w: 2560,
        h: 1440,
    };
    let e2 = overlay_edges(hidpi, margins, 1.5);
    assert_eq!(e2.monitor.y, -200);
    assert_eq!(e2.top.outer, -200 + 144);
    assert_eq!(e2.top.inner, -200 + 144 + 115);
    assert!(!overlay_draws_corner_crosses());
    assert!(!overlay_draws_grid());
}

#[test]
fn delta_rle_roundtrip_keyframe_half_res_crc() {
    let mut rgb = Vec::new();
    for i in 0..106u16 {
        rgb.push([(i % 40) as u8, 20, 80]);
    }
    let raw: Vec<u8> = rgb.iter().flat_map(|p| p.iter().copied()).collect();
    let key = encode_transport(1, FLAG_STATIC_HOLD, &rgb, &[], true, true);
    let key_frame = decode_stream(&key).expect("keyframe");
    assert_eq!(key_frame.flags & FLAG_FULL, FLAG_FULL);
    assert_eq!(expand_frame_rgb(&key_frame, &[]).unwrap(), raw);

    let mut next = rgb.clone();
    next[10] = [9, 9, 9];
    let delta = encode_transport(2, 0, &next, &raw, false, false);
    let delta_frame = decode_stream(&delta).expect("delta");
    assert_eq!(delta_frame.flags & FLAG_DELTA_RLE, FLAG_DELTA_RLE);
    let restored = expand_frame_rgb(&delta_frame, &raw).unwrap();
    let next_raw: Vec<u8> = next.iter().flat_map(|p| p.iter().copied()).collect();
    assert_eq!(restored, next_raw);
    assert!(delta.len() < key.len());

    let half = encode_transport(3, 0, &rgb, &raw, false, true);
    let half_frame = decode_stream(&half).expect("half");
    if half_frame.flags & FLAG_HALF_RES != 0 {
        let expanded = expand_frame_rgb(&half_frame, &raw).unwrap();
        assert_eq!(expanded.len(), raw.len());
        let direct = half_res_expand(
            &rgb.iter().step_by(2).flat_map(|p| p.iter().copied()).collect::<Vec<_>>(),
            106,
        )
        .unwrap();
        assert_eq!(direct.len(), raw.len());
    }

    let mut bad = key.clone();
    bad[12] ^= 0x11;
    assert_eq!(decode_stream(&bad), Err(DecodeError::BadCrc));

    eprintln!(
        "packet_bytes full={} delta={} half_candidate={}",
        key.len(),
        delta.len(),
        encode_transport(5, 0, &rgb, &raw, false, true).len()
    );

    let gaming = encode_transport(4, FLAG_RAW_LOW_LATENCY, &rgb, &raw, false, true);
    let g = decode_stream(&gaming).unwrap();
    assert_eq!(g.flags & FLAG_FULL, FLAG_FULL);
    assert_eq!(g.flags & FLAG_HALF_RES, 0);
    assert_eq!(g.rgb, raw);
}

#[test]
fn offset_depth_clamp_rejects_pixel_mixup() {
    use ambilight_core::scan::{clamp_margins, ScanMargins, SideMargin};
    for raw in [-20.0, 127.0, 536.0] {
        let mut m = ScanMargins {
            top: SideMargin {
                offset_pct: raw,
                depth_pct: raw,
            },
            right: SideMargin {
                offset_pct: raw,
                depth_pct: raw,
            },
            bottom: SideMargin {
                offset_pct: raw,
                depth_pct: raw,
            },
            left: SideMargin {
                offset_pct: raw,
                depth_pct: raw,
            },
        };
        clamp_margins(&mut m);
        for side in [m.top, m.right, m.bottom, m.left] {
            assert!(side.offset_pct >= 0.0 && side.offset_pct <= 45.0, "offset {raw}");
            assert!(side.depth_pct >= 1.0 && side.depth_pct <= 40.0, "depth {raw}");
            assert!(side.offset_pct + side.depth_pct <= 50.0 + 0.01);
        }
        assert!(m.top.offset_pct + m.top.depth_pct + m.bottom.offset_pct + m.bottom.depth_pct <= 100.0 + 0.01);
        assert!(m.left.offset_pct + m.left.depth_pct + m.right.offset_pct + m.right.depth_pct <= 100.0 + 0.01);
    }
}

#[test]
fn default_lut_has_rects_for_16_9_and_21_9() {
    use ambilight_core::mapping::{build_sampling_lut_ex, ensure_default_layouts};
    use std::collections::HashMap;

    for (w, h, label) in [(1920, 1080, "16:9"), (2560, 1080, "21:9")] {
        let monitors = vec![mon("m1", 0, w, h, 1.0, Rotation::Deg0, true)];
        let mut strips = vec![StripDevice {
            device_id: "al-d4cbada4".into(),
            led_count: 106,
            layout: None,
            segments: vec![StripSegment {
                start_led: 0,
                led_count: 106,
                reverse: false,
                anchors: vec![],
                canvas: None,
            }],
        }];
        ensure_default_layouts(&monitors, &mut strips, &[("al-d4cbada4".into(), 106)]);
        let lut = build_sampling_lut_ex(
            &monitors,
            &strips,
            &HashMap::new(),
            false,
            ambilight_core::scan::LetterboxPct::default(),
        );
        let rects = lut.leds.iter().filter(|l| l.rect.is_some()).count();
        assert_eq!(lut.leds.len(), 106, "{label} led count");
        assert!(rects >= 100, "{label} LUT must have real rects, got {rects}");
        assert!(lut.leds.iter().all(|l| l.rect.as_ref().map(|r| r.w >= 1 && r.h >= 1).unwrap_or(false)));
    }
}

#[test]
fn full_vs_delta_rle_compat_switch() {
    let mut rgb = Vec::new();
    for i in 0..40u16 {
        rgb.push([(i % 20) as u8, 8, 16]);
    }
    let raw: Vec<u8> = rgb.iter().flat_map(|p| p.iter().copied()).collect();
    let mut next = rgb.clone();
    next[3] = [1, 2, 3];
    let auto = encode_transport_mode(2, 0, &next, &raw, false, false, false);
    let auto_frame = decode_stream(&auto).expect("auto");
    assert_eq!(auto_frame.flags & FLAG_DELTA_RLE, FLAG_DELTA_RLE);
    let compat = encode_transport_mode(3, 0, &next, &raw, false, false, true);
    let compat_frame = decode_stream(&compat).expect("compat");
    assert_eq!(compat_frame.flags & FLAG_FULL, FLAG_FULL);
    assert_eq!(compat_frame.flags & FLAG_DELTA_RLE, 0);
    assert_eq!(compat_frame.rgb, next.iter().flat_map(|p| p.iter().copied()).collect::<Vec<_>>());
}

#[test]
fn v2_pong_is_not_classified_legacy() {
    let b = parse_legacy_pong("ESP32_PONG|c0bc88|Ambilight_88|60|2.2.0|0|0|1", "10.0.0.2").unwrap();
    assert!(b.v2);
    let old = parse_legacy_pong("ESP32_PONG|1a2b3c|Ambilight_3c|60|1.13.0|0|0|1", "192.168.1.4").unwrap();
    assert!(!old.v2);
}

#[test]
fn wizard_lease_expires_after_nine_seconds() {
    let mut lease = OwnerLease::default();
    lease.acquire(LeaseOwner::Wizard, 1_000);
    assert!(!lease.expire_wizard(1_000 + 8_999));
    assert!(lease.expire_wizard(1_000 + 9_000));
}

fn ring_layout(
    start: &str,
    clockwise: bool,
    corners: &[(&str, u16, f32, f32)],
) -> StripLayout {
    StripLayout {
        shape: "ring".into(),
        clockwise,
        start_corner: start.into(),
        start_led: corners.first().map(|c| c.1).unwrap_or(0),
        corner_1_led: corners.get(1).map(|c| c.1).unwrap_or(0),
        corner_2_led: corners.get(2).map(|c| c.1).unwrap_or(0),
        corner_3_led: corners.get(3).map(|c| c.1).unwrap_or(0),
        end_led: 107,
        gap_leds: 0,
        monitor_ids: vec!["m1".into()],
        corners: corners
            .iter()
            .map(|(name, led, u, v)| CornerAnchor {
                led_index: *led,
                monitor_stable_id: "m1".into(),
                corner: (*name).into(),
                u: *u,
                v: *v,
            })
            .collect(),
    }
}

fn strip_with(layout: StripLayout) -> StripDevice {
    StripDevice {
        device_id: "al-map".into(),
        led_count: 108,
        layout: Some(layout),
        segments: vec![],
    }
}

fn edge_of(lut: &ambilight_core::mapping::SamplingLut, led: usize) -> &'static str {
    let r = lut.leds[led].rect.as_ref().expect("mapped LED needs a rect");
    let cx = r.x + r.w / 2;
    let cy = r.y + r.h / 2;
    let dx = 1920 * 12 / 100;
    let dy = 1080 * 12 / 100;
    if cy < dy && cx > dx && cx < 1920 - dx {
        "top"
    } else if cy > 1080 - dy && cx > dx && cx < 1920 - dx {
        "bottom"
    } else if cx < dx {
        "left"
    } else if cx > 1920 - dx {
        "right"
    } else if cy < dy {
        "top"
    } else if cy > 1080 - dy {
        "bottom"
    } else {
        "mid"
    }
}

#[test]
fn corner_indices_move_sampled_rects() {
    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let base = build_sampling_lut(
        &monitors,
        &[strip_with(ring_layout(
            "tl",
            true,
            &[
                ("tl", 0, 0.0, 0.0),
                ("tr", 34, 1.0, 0.0),
                ("br", 53, 1.0, 1.0),
                ("bl", 87, 0.0, 1.0),
            ],
        ))],
    );
    let moved = build_sampling_lut(
        &monitors,
        &[strip_with(ring_layout(
            "tl",
            true,
            &[
                ("tl", 0, 0.0, 0.0),
                ("tr", 50, 1.0, 0.0),
                ("br", 69, 1.0, 1.0),
                ("bl", 87, 0.0, 1.0),
            ],
        ))],
    );
    assert_eq!(edge_of(&base, 10), "top");
    assert_eq!(edge_of(&base, 40), "right", "LED 40 sits on the right with TR=34");
    assert_eq!(edge_of(&moved, 10), "top");
    assert_eq!(edge_of(&moved, 40), "top", "moving TR to 50 must keep LED 40 on the top");
    assert_ne!(
        base.leds[40].rect.as_ref().unwrap().y,
        moved.leds[40].rect.as_ref().unwrap().y,
        "corner index change must move the sampled rect"
    );
}

#[test]
fn start_offset_wraps_closed_ring_bands() {
    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let lut = build_sampling_lut(
        &monitors,
        &[strip_with(ring_layout(
            "tl",
            true,
            &[
                ("tl", 5, 0.0, 0.0),
                ("tr", 39, 1.0, 0.0),
                ("br", 58, 1.0, 1.0),
                ("bl", 92, 0.0, 1.0),
            ],
        ))],
    );
    assert_eq!(edge_of(&lut, 10), "top", "start LED 5 puts LED 10 on the top edge");
    assert_eq!(edge_of(&lut, 100), "left", "LEDs after BL wrap onto the closing left edge");
    assert_eq!(edge_of(&lut, 0), "left", "LEDs before start wrap onto the closing edge");
    let wrap = lut.leds[0].rect.as_ref().unwrap();
    assert!(
        wrap.w < 200 && wrap.h < 200,
        "wrap LEDs must use edge-band slices, not a fat point sample, got {}x{}",
        wrap.w,
        wrap.h
    );
}

#[test]
fn start_corner_and_direction_change_which_edge_led0_sees() {
    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let bl = build_sampling_lut(
        &monitors,
        &[strip_with(ring_layout(
            "bl",
            true,
            &[
                ("bl", 0, 0.0, 1.0),
                ("br", 34, 1.0, 1.0),
                ("tr", 55, 1.0, 0.0),
                ("tl", 74, 0.0, 0.0),
            ],
        ))],
    );
    let ccw = build_sampling_lut(
        &monitors,
        &[strip_with(ring_layout(
            "tl",
            false,
            &[
                ("tl", 0, 0.0, 0.0),
                ("bl", 21, 0.0, 1.0),
                ("br", 55, 1.0, 1.0),
                ("tr", 74, 1.0, 0.0),
            ],
        ))],
    );
    assert_eq!(edge_of(&bl, 10), "bottom", "CW from BL starts along the bottom");
    assert_eq!(edge_of(&ccw, 10), "left", "CCW from TL starts down the left");
}

#[test]
fn open_u_corner_indices_move_sampled_rects() {
    let monitors = vec![mon_wh("m1", 1920, 1080)];
    let layout = |c1: u16, c2: u16| StripLayout {
        shape: "u".into(),
        clockwise: true,
        start_corner: "bl".into(),
        start_led: 0,
        corner_1_led: c1,
        corner_2_led: c2,
        corner_3_led: 107,
        end_led: 107,
        gap_leds: 0,
        monitor_ids: vec!["m1".into()],
        corners: vec![
            CornerAnchor { led_index: 0, monitor_stable_id: "m1".into(), corner: "bl".into(), u: 0.0, v: 1.0 },
            CornerAnchor { led_index: c1, monitor_stable_id: "m1".into(), corner: "tl".into(), u: 0.0, v: 0.0 },
            CornerAnchor { led_index: c2, monitor_stable_id: "m1".into(), corner: "tr".into(), u: 1.0, v: 0.0 },
            CornerAnchor { led_index: 107, monitor_stable_id: "m1".into(), corner: "br".into(), u: 1.0, v: 1.0 },
        ],
    };
    let base = build_sampling_lut(&monitors, &[strip_with(layout(30, 70))]);
    let moved = build_sampling_lut(&monitors, &[strip_with(layout(50, 80))]);
    assert_eq!(edge_of(&base, 15), "left");
    assert_eq!(edge_of(&base, 40), "top");
    assert_eq!(edge_of(&moved, 15), "left");
    assert_eq!(edge_of(&moved, 40), "left", "moving TL from 30 to 50 must keep LED 40 on the left");
}

#[test]
fn rescale_108_to_106_preserves_corner_proportions() {
    use ambilight_core::mapping::{align_strip_to_led_count, rescale_layout_count};
    let mut layout = ring_layout(
        "tl",
        true,
        &[
            ("tl", 0, 0.0, 0.0),
            ("tr", 34, 1.0, 0.0),
            ("br", 53, 1.0, 1.0),
            ("bl", 87, 0.0, 1.0),
        ],
    );
    rescale_layout_count(&mut layout, 108, 106);
    let idx: Vec<u16> = layout.corners.iter().map(|c| c.led_index).collect();
    assert_eq!(idx, vec![0, 33, 52, 85]);
    let mut strip = strip_with(ring_layout(
        "tl",
        true,
        &[
            ("tl", 0, 0.0, 0.0),
            ("tr", 34, 1.0, 0.0),
            ("br", 53, 1.0, 1.0),
            ("bl", 87, 0.0, 1.0),
        ],
    ));
    strip.led_count = 108;
    align_strip_to_led_count(&mut strip, 106);
    assert_eq!(strip.led_count, 106);
    let idx: Vec<u16> = strip.layout.unwrap().corners.iter().map(|c| c.led_index).collect();
    assert_eq!(idx, vec![0, 33, 52, 85]);
}
