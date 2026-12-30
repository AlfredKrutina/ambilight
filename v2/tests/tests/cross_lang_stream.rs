use std::fs;
use std::path::PathBuf;
use std::process::Command;

use ambilight_core::stream::{
    cobs_encode, delta_bytes, encode_frame, encode_transport, half_res_expand, half_res_rgb,
    raw_rgb_bytes, rle_encode, StreamFrame, FLAG_CALIB_SINGLE, FLAG_DELTA_RLE, FLAG_FULL,
    FLAG_HALF_RES, FLAG_STATIC_HOLD,
};
use ambilight_v2_tests::{LED_COUNT, MAGENTA, YELLOW};
use serde_json::Value;

fn youtube_rgb() -> Vec<[u8; 3]> {
    let n = LED_COUNT as usize;
    (0..n)
        .map(|i| if i < n / 2 { MAGENTA } else { YELLOW })
        .collect()
}

fn youtube_bytes() -> Vec<u8> {
    raw_rgb_bytes(&youtube_rgb())
}

fn write_session(path: &PathBuf, packets: &[(bool, Vec<u8>)]) {
    let mut buf = b"ALTS".to_vec();
    buf.extend_from_slice(&(packets.len() as u32).to_le_bytes());
    for (usb, bytes) in packets {
        buf.push(u8::from(*usb));
        buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        buf.extend_from_slice(bytes);
    }
    fs::write(path, buf).expect("write session");
}

fn run_host(packets: &[(bool, Vec<u8>)]) -> Value {
    let exe = PathBuf::from(env!("HOST_PARSER_EXE"));
    assert!(exe.is_file(), "missing host parser {}", exe.display());
    let dir = std::env::temp_dir().join("ambilight-v2-cross-lang");
    fs::create_dir_all(&dir).unwrap();
    let session = dir.join(format!(
        "session-{}-{}-{}.bin",
        std::process::id(),
        packets.len(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    write_session(&session, packets);
    let out = Command::new(&exe)
        .arg(&session)
        .output()
        .unwrap_or_else(|e| panic!("run {}: {e}", exe.display()));
    assert!(
        out.status.success(),
        "host parser failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).expect("host json")
}

fn wrap(usb: bool, frame: Vec<u8>) -> (bool, Vec<u8>) {
    if usb {
        (true, cobs_encode(&frame))
    } else {
        (false, frame)
    }
}

fn assert_stats_ok(v: &Value, owner: &str) {
    assert_eq!(v["crc_err"], 0, "crc_err");
    assert_eq!(v["dropped_seq"], 0, "dropped_seq");
    assert_eq!(v["active_owner"], owner, "active_owner");
}

fn rgb_from_json(v: &Value) -> Vec<[u8; 3]> {
    v["rgb"]
        .as_array()
        .expect("rgb")
        .iter()
        .map(|px| {
            let a = px.as_array().unwrap();
            [
                a[0].as_u64().unwrap() as u8,
                a[1].as_u64().unwrap() as u8,
                a[2].as_u64().unwrap() as u8,
            ]
        })
        .collect()
}

fn assert_youtube_halves(decoded: &[[u8; 3]]) {
    assert_eq!(decoded.len(), LED_COUNT as usize);
    let mid = decoded.len() / 2;
    for (i, px) in decoded.iter().enumerate() {
        let expect = if i < mid { MAGENTA } else { YELLOW };
        assert_eq!(*px, expect, "LED {i}");
    }
}

fn full_packet(seq: u16, flags: u8) -> Vec<u8> {
    encode_transport(seq, flags | FLAG_FULL, &youtube_rgb(), &[], true, false)
}

fn delta_packets() -> (Vec<u8>, Vec<u8>, Vec<[u8; 3]>) {
    let first = youtube_rgb();
    let mut second = first.clone();
    second[0] = [254, 0, 255];
    let baseline = encode_transport(1, 0, &first, &[], true, false);
    let prev = raw_rgb_bytes(&first);
    let curr = raw_rgb_bytes(&second);
    let payload = rle_encode(&delta_bytes(&prev, &curr));
    let delta = encode_frame(&StreamFrame {
        flags: FLAG_DELTA_RLE,
        seq: 2,
        led_count: LED_COUNT,
        offset: 0,
        rgb: payload,
    });
    (baseline, delta, second)
}

fn half_packet() -> (Vec<u8>, Vec<u8>) {
    let rgb = youtube_rgb();
    let payload = half_res_rgb(&rgb);
    let frame = encode_frame(&StreamFrame {
        flags: FLAG_HALF_RES,
        seq: 1,
        led_count: LED_COUNT,
        offset: 0,
        rgb: payload.clone(),
    });
    let expanded = half_res_expand(&payload, LED_COUNT).expect("half expand");
    (frame, expanded)
}

#[test]
fn rust_packets_roundtrip_c_parser_raw_and_usb() {
    for usb in [false, true] {
        let full = full_packet(1, 0);
        assert_eq!(full[0], b'A');
        assert_eq!(full[1], b'L');
        assert_eq!(full[2], 2);
        assert_ne!(full[3] & FLAG_FULL, 0);

        let v = run_host(&[wrap(usb, full)]);
        assert_stats_ok(&v, "stream");
        assert_youtube_halves(&rgb_from_json(&v));

        let (base, delta, expect) = delta_packets();
        assert_ne!(delta[3] & FLAG_DELTA_RLE, 0);
        let v = run_host(&[wrap(usb, base), wrap(usb, delta)]);
        assert_stats_ok(&v, "stream");
        assert_eq!(rgb_from_json(&v), expect);

        let (half, expanded) = half_packet();
        assert_ne!(half[3] & FLAG_HALF_RES, 0);
        let v = run_host(&[wrap(usb, half)]);
        assert_stats_ok(&v, "stream");
        let got = rgb_from_json(&v);
        let expect_half: Vec<[u8; 3]> = expanded
            .chunks_exact(3)
            .map(|c| [c[0], c[1], c[2]])
            .collect();
        assert_eq!(got, expect_half);
        let mid = LED_COUNT as usize / 2;
        assert_eq!(got[0], MAGENTA);
        assert_eq!(got[mid], YELLOW);

        let hold = full_packet(1, FLAG_STATIC_HOLD);
        assert_ne!(hold[3] & FLAG_STATIC_HOLD, 0);
        let v = run_host(&[wrap(usb, hold)]);
        assert_stats_ok(&v, "stream");
        assert_youtube_halves(&rgb_from_json(&v));

        let calib = full_packet(1, FLAG_CALIB_SINGLE);
        assert_ne!(calib[3] & FLAG_CALIB_SINGLE, 0);
        let v = run_host(&[wrap(usb, calib)]);
        assert_eq!(v["crc_err"], 0);
        assert_eq!(v["dropped_seq"], 0);
        assert_eq!(v["active_owner"], "wizard");
        assert_youtube_halves(&rgb_from_json(&v));
    }
}

#[test]
fn generated_bytes_are_stable_across_usb_cobs() {
    let raw = full_packet(7, 0);
    let usb = cobs_encode(&raw);
    assert_eq!(usb.last().copied(), Some(0));
    assert_ne!(usb, raw);
    assert_eq!(&youtube_bytes()[..3], &MAGENTA);
}
