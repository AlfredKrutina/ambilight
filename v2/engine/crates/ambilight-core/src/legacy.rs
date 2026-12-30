pub const LEGACY_OTA_SLOT_BYTES: u64 = 0x1E0000;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct LegacyOtaPlan {
    pub fits: bool,
    pub binary_bytes: u64,
    pub slot_bytes: u64,
    pub usb_fallback: bool,
}

pub fn legacy_ota_fits(binary_bytes: u64) -> LegacyOtaPlan {
    let fits = binary_bytes > 0 && binary_bytes <= LEGACY_OTA_SLOT_BYTES;
    LegacyOtaPlan {
        fits,
        binary_bytes,
        slot_bytes: LEGACY_OTA_SLOT_BYTES,
        usb_fallback: !fits,
    }
}

pub fn ota_http_payload(url: &str) -> Option<String> {
    if url.len() < 12 || url.len() > 1300 {
        return None;
    }
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return None;
    }
    if url.bytes().any(|c| c < 0x20 || c == 0x7f) {
        return None;
    }
    Some(format!("OTA_HTTP {url}"))
}
