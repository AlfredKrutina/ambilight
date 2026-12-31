use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ha::HaConfig;

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct SavedDevice {
    pub id: String,
    #[serde(default)]
    pub ip: String,
    #[serde(default)]
    pub usb_path: String,
    #[serde(default)]
    pub fw: String,
    #[serde(default)]
    pub led_count: u16,
    #[serde(default)]
    pub v2: bool,
    #[serde(default)]
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub ha_url: String,
    #[serde(default = "default_entity")]
    pub ha_entity: String,
    #[serde(default)]
    pub ha_token_set: bool,
    #[serde(default)]
    pub manual_ip: String,
    #[serde(default = "default_startup")]
    pub startup_mode: String,
    #[serde(default = "default_capture")]
    pub capture: String,
    #[serde(default = "default_cap")]
    pub brightness_cap: u8,
    #[serde(default = "default_wake")]
    pub wake: String,
    #[serde(default = "default_true")]
    pub start_with_windows: bool,
    #[serde(default = "default_true")]
    pub start_minimized: bool,
    #[serde(default)]
    pub auto_switch: bool,
    #[serde(default)]
    pub allow_auto_music: bool,
    #[serde(default = "default_perf")]
    pub performance: String,
    #[serde(default)]
    pub saved_devices: Vec<SavedDevice>,
    #[serde(default)]
    pub saved_layout: Vec<ambilight_core::mapping::StripDevice>,
    #[serde(default)]
    pub scan_margins: HashMap<String, ambilight_core::scan::ScanMargins>,
    /// Music mapper gain, 0..100. Independent of lamp brightness.
    #[serde(default = "default_music_energy")]
    pub music_energy: u8,
    /// Music mapper profile: pulse | spectrum | bass | ambient.
    #[serde(default = "default_music_profile")]
    pub music_profile: String,
    /// Light preset: warm | cool | night | custom.
    #[serde(default = "default_light_profile")]
    pub light_profile: String,
    /// `auto` = Delta+RLE, `compat` = FULL frames only.
    #[serde(default = "default_stream_encoding")]
    pub stream_encoding: String,
    #[serde(default = "default_true")]
    pub saved_power: bool,
    #[serde(default = "default_brightness")]
    pub saved_brightness: u8,
    #[serde(default)]
    pub letterbox: bool,
    /// When true, sudden LED color jumps are written to engine.log. Off in normal use.
    #[serde(default)]
    pub debug_color_log: bool,
}

fn default_entity() -> String {
    "light.ambilight".into()
}
fn default_startup() -> String {
    "screen".into()
}
fn default_music_energy() -> u8 {
    70
}
fn default_music_profile() -> String {
    "spectrum".into()
}
fn default_light_profile() -> String {
    "custom".into()
}

pub fn normalize_music_profile(s: &str) -> String {
    ambilight_core::music::MusicProfile::parse(s).as_str().into()
}

pub fn normalize_light_profile(s: &str) -> String {
    match s.trim().to_ascii_lowercase().as_str() {
        "warm" => "warm".into(),
        "cool" => "cool".into(),
        "night" => "night".into(),
        _ => "custom".into(),
    }
}

pub fn light_profile_look(profile: &str) -> Option<([u8; 3], u16)> {
    match normalize_light_profile(profile).as_str() {
        "warm" => Some(([255, 166, 87], 2700)),
        "cool" => Some(([201, 226, 255], 5600)),
        "night" => Some(([140, 78, 32], 2200)),
        _ => None,
    }
}
fn default_stream_encoding() -> String {
    "compat".into()
}

pub fn migrate_mode(mode: &str) -> String {
    match mode.trim().to_ascii_lowercase().as_str() {
        "pc" | "" => "screen".into(),
        other => other.to_string(),
    }
}
fn default_capture() -> String {
    "realistic".into()
}
fn default_cap() -> u8 {
    100
}
fn default_wake() -> String {
    "restore".into()
}
fn default_true() -> bool {
    true
}
fn default_brightness() -> u8 {
    40
}
fn default_perf() -> String {
    "auto".into()
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ha_url: String::new(),
            ha_entity: default_entity(),
            ha_token_set: false,
            manual_ip: String::new(),
            startup_mode: default_startup(),
            capture: default_capture(),
            brightness_cap: default_cap(),
            wake: default_wake(),
            start_with_windows: true,
            start_minimized: true,
            auto_switch: false,
            allow_auto_music: false,
            performance: default_perf(),
            saved_devices: Vec::new(),
            saved_layout: Vec::new(),
            scan_margins: HashMap::new(),
            music_energy: default_music_energy(),
            music_profile: default_music_profile(),
            light_profile: default_light_profile(),
            stream_encoding: default_stream_encoding(),
            saved_power: true,
            saved_brightness: default_brightness(),
            letterbox: false,
            debug_color_log: false,
        }
    }
}

pub fn config_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("AmbiLightV2");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".ambilight-v2");
    }
    PathBuf::from(".").join("AmbiLightV2")
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn log_dir() -> PathBuf {
    if let Ok(appdata) = std::env::var("APPDATA") {
        return PathBuf::from(appdata).join("AmbiLightV2");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".ambilight-v2");
    }
    PathBuf::from(".").join("AmbiLightV2")
}

pub fn log_path() -> PathBuf {
    let preferred = log_dir().join("engine.log");
    if preferred.parent().map(|p| std::fs::create_dir_all(p).is_ok()).unwrap_or(false) {
        return preferred;
    }
    config_dir().join("engine.log")
}

pub fn load() -> AppConfig {
    let path = config_path();
    let Ok(text) = fs::read_to_string(&path) else {
        return AppConfig::default();
    };
    let mut cfg: AppConfig = serde_json::from_str(&text).unwrap_or_default();
    cfg.startup_mode = migrate_mode(&cfg.startup_mode);
    cfg.music_energy = cfg.music_energy.min(100);
    cfg.saved_brightness = cfg.saved_brightness.min(100);
    cfg.music_profile = normalize_music_profile(&cfg.music_profile);
    cfg.light_profile = normalize_light_profile(&cfg.light_profile);
    if cfg.stream_encoding != "auto" {
        cfg.stream_encoding = "compat".into();
    }
    for m in cfg.scan_margins.values_mut() {
        ambilight_core::scan::clamp_margins(m);
    }
    cfg
}

pub fn save(cfg: &AppConfig) -> std::io::Result<()> {
    let dir = config_dir();
    fs::create_dir_all(&dir)?;
    let text = serde_json::to_string_pretty(cfg).unwrap_or_else(|_| "{}".into());
    fs::write(config_path(), text)
}

const CRED_TARGET: &str = "AmbiLightV2/HA_TOKEN";

pub fn load_ha() -> HaConfig {
    let file = load();
    let mut url = file.ha_url;
    let mut token = cred_read().unwrap_or_default();
    let mut entity = if file.ha_entity.is_empty() {
        default_entity()
    } else {
        file.ha_entity
    };

    if url.is_empty() {
        url = std::env::var("AMBILIGHT_HA_URL").unwrap_or_default();
    }
    if token.is_empty() {
        token = std::env::var("AMBILIGHT_HA_TOKEN").unwrap_or_default();
    }
    if let Ok(env_entity) = std::env::var("AMBILIGHT_HA_ENTITY") {
        if !env_entity.is_empty() && url.is_empty() {
            entity = env_entity;
        }
    }

    HaConfig { url, token, entity }
}

pub fn save_ha(url: &str, token: Option<&str>, entity: &str) -> std::io::Result<()> {
    let mut cfg = load();
    cfg.ha_url = url.trim().to_string();
    if !entity.trim().is_empty() {
        cfg.ha_entity = entity.trim().to_string();
    }
    if let Some(tok) = token {
        if tok.is_empty() {
            cred_delete();
            cfg.ha_token_set = false;
        } else if cred_write(tok) {
            cfg.ha_token_set = true;
        } else {
            return Err(std::io::Error::other("credential store failed"));
        }
    }
    save(&cfg)
}

#[cfg(windows)]
fn cred_write(secret: &str) -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::Security::Credentials::{
        CredWriteW, CREDENTIALW, CRED_FLAGS, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
    };

    let mut target: Vec<u16> = CRED_TARGET.encode_utf16().chain(std::iter::once(0)).collect();
    let mut user: Vec<u16> = "AmbiLightV2".encode_utf16().chain(std::iter::once(0)).collect();
    let blob = secret.as_bytes();
    let cred = CREDENTIALW {
        Flags: CRED_FLAGS(0),
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target.as_mut_ptr()),
        Comment: PWSTR::null(),
        LastWritten: FILETIME::default(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: blob.as_ptr() as *mut u8,
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        AttributeCount: 0,
        Attributes: std::ptr::null_mut(),
        TargetAlias: PWSTR::null(),
        UserName: PWSTR(user.as_mut_ptr()),
    };
    unsafe { CredWriteW(&cred, 0).is_ok() }
}

#[cfg(windows)]
fn cred_read() -> Option<String> {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{CredFree, CredReadW, CREDENTIALW, CRED_TYPE_GENERIC};

    let target: Vec<u16> = CRED_TARGET.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let mut cred: *mut CREDENTIALW = std::ptr::null_mut();
        if CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, 0, &mut cred).is_err()
            || cred.is_null()
        {
            return None;
        }
        let c = &*cred;
        let slice = std::slice::from_raw_parts(c.CredentialBlob, c.CredentialBlobSize as usize);
        let token = String::from_utf8_lossy(slice).into_owned();
        CredFree(cred as *const _);
        if token.is_empty() {
            None
        } else {
            Some(token)
        }
    }
}

#[cfg(windows)]
fn cred_delete() {
    use windows::core::PCWSTR;
    use windows::Win32::Security::Credentials::{CredDeleteW, CRED_TYPE_GENERIC};
    let target: Vec<u16> = CRED_TARGET.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let _ = CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, 0);
    }
}

#[cfg(not(windows))]
fn cred_write(secret: &str) -> bool {
    let dir = config_dir();
    let _ = fs::create_dir_all(&dir);
    fs::write(dir.join("ha.token"), secret).is_ok()
}

#[cfg(not(windows))]
fn cred_read() -> Option<String> {
    fs::read_to_string(config_dir().join("ha.token"))
        .ok()
        .filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_disable_auto_switch_and_keep_brightness() {
        let cfg = AppConfig::default();
        assert!(!cfg.auto_switch);
        assert!(!cfg.letterbox);
        assert_eq!(cfg.saved_brightness, 40);
        assert_eq!(cfg.startup_mode, "screen");
        assert_eq!(cfg.music_energy, 70);
        assert_eq!(cfg.stream_encoding, "compat");
    }

    #[test]
    fn missing_auto_switch_deserializes_false() {
        let cfg: AppConfig = serde_json::from_str("{}").unwrap();
        assert!(!cfg.auto_switch);
        assert_eq!(cfg.saved_brightness, 40);
        assert_eq!(cfg.stream_encoding, "compat");
        assert!(!cfg.letterbox);
    }
}

#[cfg(not(windows))]
fn cred_delete() {
    let _ = fs::remove_file(config_dir().join("ha.token"));
}
