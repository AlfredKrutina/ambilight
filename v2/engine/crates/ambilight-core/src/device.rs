use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::protocol::{
    ids_same_board, prefer_canonical_id, sanitize_led_count, Beacon, DeviceId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TransportKind {
    Usb,
    Wifi,
    Cached,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DeviceKey(pub String);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DeviceRecord {
    pub id: DeviceId,
    pub legacy_id: Option<String>,
    pub ip: Option<String>,
    pub usb_path: Option<String>,
    pub fw: String,
    pub led_count: u16,
    pub rssi: i32,
    pub v2: bool,
    pub transport: TransportKind,
    pub last_seen_ms: u64,
}

/// Merge mDNS, UDP beacon, cached IP and USB by canonical id and aliases
/// (`al-d4cbada4` ↔ `AFCBADA4`). DHCP IP changes remap silently. USB wins over Wi-Fi.
#[derive(Default)]
pub struct DeviceRegistry {
    by_id: HashMap<String, DeviceRecord>,
    host_led: HashMap<String, u16>,
}

impl DeviceRegistry {
    fn find_key(&self, id: &str, legacy_id: Option<&str>, ip: Option<&str>) -> Option<String> {
        if self.by_id.contains_key(id) {
            return Some(id.to_string());
        }
        for (key, rec) in &self.by_id {
            if ids_same_board(key, id) || ids_same_board(&rec.id.0, id) {
                return Some(key.clone());
            }
            if let Some(legacy) = legacy_id {
                if ids_same_board(key, legacy)
                    || rec.legacy_id.as_deref().is_some_and(|v| ids_same_board(v, legacy) || ids_same_board(v, id))
                    || ids_same_board(&rec.id.0, legacy)
                {
                    return Some(key.clone());
                }
            }
            if let Some(existing_legacy) = rec.legacy_id.as_deref() {
                if ids_same_board(existing_legacy, id) {
                    return Some(key.clone());
                }
            }
            if let (Some(want_ip), Some(have_ip)) = (ip, rec.ip.as_deref()) {
                if !want_ip.is_empty() && want_ip == have_ip {
                    return Some(key.clone());
                }
            }
        }
        None
    }

    fn rekey(&mut self, old_key: &str, new_key: &str) {
        if old_key == new_key {
            return;
        }
        if let Some(mut rec) = self.by_id.remove(old_key) {
            rec.id = DeviceId::new(new_key);
            if let Some(existing) = self.by_id.get_mut(new_key) {
                merge_record(existing, rec);
            } else {
                self.by_id.insert(new_key.to_string(), rec);
            }
        }
    }

    pub fn upsert_beacon(&mut self, mut beacon: Beacon, now_ms: u64, via: TransportKind) {
        beacon.led_count = sanitize_led_count(beacon.led_count as i64);
        if beacon.legacy_id.is_none() {
            beacon.legacy_id = crate::protocol::legacy_id_from_v2(&beacon.id.0);
        }
        let ip = if beacon.ip.is_empty() {
            None
        } else {
            Some(beacon.ip.as_str())
        };
        let found = self.find_key(&beacon.id.0, beacon.legacy_id.as_deref(), ip);
        let canonical = if let Some(ref old) = found {
            prefer_canonical_id(old, &beacon.id.0)
        } else {
            beacon.id.0.clone()
        };
        if let Some(old) = found {
            self.rekey(&old, &canonical);
        }
        let locked_led = self.host_led.get(&canonical).copied();
        match self.by_id.get_mut(&canonical) {
            Some(existing) => {
                if !beacon.fw.is_empty()
                    && (existing.fw.is_empty() || fw_not_older(&beacon.fw, &existing.fw))
                {
                    existing.fw = beacon.fw;
                }
                if beacon.led_count != 0 {
                    if let Some(locked) = locked_led {
                        if beacon.led_count == locked {
                            existing.led_count = locked;
                        }
                    } else {
                        existing.led_count = beacon.led_count;
                    }
                }
                if beacon.rssi != 0 {
                    existing.rssi = beacon.rssi;
                }
                existing.v2 = existing.v2 || beacon.v2 || canonical.starts_with("al-");
                if beacon.legacy_id.is_some() {
                    existing.legacy_id = beacon.legacy_id;
                } else if existing.legacy_id.is_none() {
                    existing.legacy_id = crate::protocol::legacy_id_from_v2(&canonical);
                }
                existing.last_seen_ms = now_ms;
                if !beacon.ip.is_empty() {
                    existing.ip = Some(beacon.ip);
                }
                existing.id = DeviceId::new(canonical.clone());
                if existing.usb_path.is_some() {
                    existing.transport = TransportKind::Usb;
                } else if via == TransportKind::Wifi || via == TransportKind::Cached {
                    existing.transport = via;
                }
            }
            None => {
                self.by_id.insert(
                    canonical.clone(),
                    DeviceRecord {
                        id: DeviceId::new(canonical.clone()),
                        legacy_id: beacon
                            .legacy_id
                            .or_else(|| crate::protocol::legacy_id_from_v2(&canonical)),
                        ip: if beacon.ip.is_empty() {
                            None
                        } else {
                            Some(beacon.ip)
                        },
                        usb_path: None,
                        fw: beacon.fw,
                        led_count: beacon.led_count,
                        rssi: beacon.rssi,
                        v2: beacon.v2 || canonical.starts_with("al-"),
                        transport: via,
                        last_seen_ms: now_ms,
                    },
                );
            }
        }
    }

    pub fn attach_usb(&mut self, id: DeviceId, path: String, now_ms: u64) {
        let legacy = crate::protocol::legacy_id_from_v2(&id.0);
        let found = self.find_key(&id.0, legacy.as_deref(), None);
        let canonical = if let Some(ref old) = found {
            prefer_canonical_id(old, &id.0)
        } else {
            id.0.clone()
        };
        if let Some(old) = found {
            self.rekey(&old, &canonical);
        }
        let rec = self.by_id.entry(canonical.clone()).or_insert(DeviceRecord {
            id: DeviceId::new(canonical.clone()),
            legacy_id: legacy,
            ip: None,
            usb_path: None,
            fw: String::new(),
            led_count: 0,
            rssi: 0,
            v2: id.is_v2() || canonical.starts_with("al-"),
            transport: TransportKind::Usb,
            last_seen_ms: now_ms,
        });
        rec.usb_path = Some(path);
        rec.transport = TransportKind::Usb;
        rec.last_seen_ms = now_ms;
        rec.id = DeviceId::new(canonical);
    }

    pub fn detach_usb(&mut self, path: &str) {
        for rec in self.by_id.values_mut() {
            if rec.usb_path.as_deref() == Some(path) {
                rec.usb_path = None;
                rec.transport = if rec.ip.is_some() {
                    TransportKind::Wifi
                } else {
                    TransportKind::Cached
                };
            }
        }
    }

    pub fn remap_ip(&mut self, id: &str, new_ip: String) {
        if let Some(key) = self.find_key(id, None, None) {
            if let Some(rec) = self.by_id.get_mut(&key) {
                rec.ip = Some(new_ip);
            }
        }
    }

    pub fn set_led_count(&mut self, id: &str, count: u16) -> bool {
        let Some(key) = self.find_key(id, None, None) else {
            return false;
        };
        if let Some(rec) = self.by_id.get_mut(&key) {
            rec.led_count = sanitize_led_count(count as i64);
            let locked = rec.led_count;
            let canon = key.clone();
            drop(rec);
            if locked != 0 {
                self.host_led.insert(canon, locked);
            }
            true
        } else {
            false
        }
    }

    pub fn host_led_locked(&self, id: &str) -> Option<u16> {
        let key = self.find_key(id, None, None)?;
        self.host_led.get(&key).copied()
    }

    pub fn ack_host_led_count(&mut self, id: &str, firmware_count: u16) -> bool {
        let Some(key) = self.find_key(id, None, None) else {
            return false;
        };
        let firmware_count = sanitize_led_count(firmware_count as i64);
        if let Some(locked) = self.host_led.get(&key).copied() {
            if firmware_count == locked {
                if let Some(rec) = self.by_id.get_mut(&key) {
                    rec.led_count = locked;
                }
                return true;
            }
            return false;
        }
        false
    }

    pub fn restore_saved(
        &mut self,
        id: DeviceId,
        ip: Option<String>,
        usb_path: Option<String>,
        fw: String,
        led_count: u16,
        v2: bool,
        now_ms: u64,
    ) {
        let led_count = sanitize_led_count(led_count as i64);
        let beacon = Beacon {
            id: id.clone(),
            legacy_id: crate::protocol::legacy_id_from_v2(&id.0),
            fw,
            led_count,
            ip: ip.clone().unwrap_or_default(),
            rssi: 0,
            v2,
        };
        self.upsert_beacon(beacon, now_ms, TransportKind::Cached);
        if led_count != 0 {
            let _ = self.set_led_count(&id.0, led_count);
        }
        if let Some(path) = usb_path.filter(|s| !s.is_empty()) {
            self.attach_usb(id, path, now_ms);
        }
    }

    pub fn get(&self, id: &str) -> Option<&DeviceRecord> {
        if let Some(rec) = self.by_id.get(id) {
            return Some(rec);
        }
        let key = self.find_key(id, None, None)?;
        self.by_id.get(&key)
    }

    pub fn list(&self) -> Vec<DeviceRecord> {
        let mut v: Vec<_> = self.by_id.values().cloned().collect();
        v.sort_by(|a, b| a.id.0.cmp(&b.id.0));
        v
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn preferred_transport(&self, id: &str) -> Option<TransportKind> {
        self.get(id).map(|r| r.transport)
    }
}

fn merge_record(dst: &mut DeviceRecord, src: DeviceRecord) {
    if dst.fw.is_empty() {
        dst.fw = src.fw;
    }
    if dst.led_count == 0 && src.led_count != 0 {
        dst.led_count = src.led_count;
    }
    if dst.legacy_id.is_none() {
        dst.legacy_id = src.legacy_id;
    }
    if dst.ip.is_none() {
        dst.ip = src.ip;
    }
    if dst.usb_path.is_none() {
        dst.usb_path = src.usb_path;
    }
    dst.v2 = dst.v2 || src.v2;
    if dst.usb_path.is_some() {
        dst.transport = TransportKind::Usb;
    }
    dst.last_seen_ms = dst.last_seen_ms.max(src.last_seen_ms);
    if dst.rssi == 0 {
        dst.rssi = src.rssi;
    }
}

fn fw_tuple(fw: &str) -> (u32, u32, u32) {
    let mut parts = fw.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn fw_not_older(incoming: &str, existing: &str) -> bool {
    fw_tuple(incoming) >= fw_tuple(existing)
}
