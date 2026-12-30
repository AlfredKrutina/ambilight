use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeviceId(pub String);

impl DeviceId {
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    pub fn is_v2(&self) -> bool {
        self.0.starts_with("al-") && self.0.len() == 11
    }

    pub fn is_legacy(&self) -> bool {
        self.0.starts_with("AF") && self.0.len() == 8
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Beacon {
    pub id: DeviceId,
    pub legacy_id: Option<String>,
    pub fw: String,
    pub led_count: u16,
    pub ip: String,
    pub rssi: i32,
    pub v2: bool,
}

/// V2 beacon: `ALV2|al-aabbccdd|AFAABBCC|2.0.0|60|192.168.1.8|-40`
pub fn parse_beacon(text: &str) -> Option<Beacon> {
    let t = text.trim();
    if let Some(rest) = t.strip_prefix("ALV2|") {
        let p: Vec<&str> = rest.split('|').collect();
        if p.len() < 6 {
            return None;
        }
        return Some(Beacon {
            id: DeviceId::new(p[0]),
            legacy_id: Some(p[1].to_string()),
            fw: p[2].to_string(),
            led_count: sanitize_led_count(p[3].parse().unwrap_or(0)),
            ip: p[4].to_string(),
            rssi: p[5].parse().unwrap_or(0),
            v2: true,
        });
    }
    parse_legacy_pong(t, "")
}

/// Legacy `ESP32_PONG|mac3|Ambilight_xx|leds|fw|0|temp|rej88`
pub fn parse_legacy_pong(text: &str, source_ip: &str) -> Option<Beacon> {
    let t = text.trim();
    if !t.starts_with("ESP32_PONG") {
        return None;
    }
    let p: Vec<&str> = t.split('|').collect();
    if p.len() < 5 {
        return None;
    }
    let mac3 = p[1].trim().to_ascii_uppercase();
    let id = format!("AF{mac3}");
    let fw = p[4].trim().to_string();
    // PONG is the legacy discovery reply. Firmware 2.x is a V2 lamp even on this path.
    let v2 = fw.starts_with('2');
    Some(Beacon {
        id: DeviceId::new(id),
        legacy_id: Some(format!("AF{mac3}")),
        fw,
        led_count: sanitize_led_count(p[3].parse().unwrap_or(0)),
        ip: source_ip.to_string(),
        rssi: 0,
        v2,
    })
}

pub fn is_legacy_firmware(fw: &str, v2_flag: bool) -> bool {
    let _ = fw;
    !v2_flag
}

pub const LED_COUNT_MIN: u16 = 1;
pub const LED_COUNT_MAX: u16 = 1000;

/// Valid strip length is 1..=1000. 0, 2000, negatives and other junk are unset.
pub fn sanitize_led_count(n: i64) -> u16 {
    if n >= LED_COUNT_MIN as i64 && n <= LED_COUNT_MAX as i64 {
        n as u16
    } else {
        0
    }
}

pub fn led_count_is_set(n: u16) -> bool {
    n >= LED_COUNT_MIN && n <= LED_COUNT_MAX
}

/// `al-d4cbada4` → `AFCBADA4` (legacy last-3-MAC-bytes id).
pub fn legacy_id_from_v2(id: &str) -> Option<String> {
    let rest = id.strip_prefix("al-")?;
    if rest.len() == 8 && rest.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(format!("AF{}", rest[2..].to_ascii_uppercase()))
    } else {
        None
    }
}

pub fn ids_same_board(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    if let Some(legacy) = legacy_id_from_v2(a) {
        if legacy.eq_ignore_ascii_case(b) {
            return true;
        }
    }
    if let Some(legacy) = legacy_id_from_v2(b) {
        if legacy.eq_ignore_ascii_case(a) {
            return true;
        }
    }
    false
}

pub fn prefer_canonical_id(a: &str, b: &str) -> String {
    if a.starts_with("al-") {
        a.to_string()
    } else if b.starts_with("al-") {
        b.to_string()
    } else if !a.starts_with("ip-") && !a.starts_with("usb-") {
        a.to_string()
    } else {
        b.to_string()
    }
}
