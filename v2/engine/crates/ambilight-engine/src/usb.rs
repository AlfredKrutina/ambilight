use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use ambilight_core::device::DeviceRecord;
use ambilight_core::stream::{cobs_encode, uses_v21_protocol};
use serialport::SerialPort;

use crate::runtime::{now_ms, Engine};

fn usb_ports() -> &'static Mutex<HashMap<String, Box<dyn SerialPort>>> {
    static PORTS: OnceLock<Mutex<HashMap<String, Box<dyn SerialPort>>>> = OnceLock::new();
    PORTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn with_port<T>(path: &str, f: impl FnOnce(&mut dyn SerialPort) -> std::io::Result<T>) -> std::io::Result<T> {
    let mut map = usb_ports()
        .lock()
        .map_err(|_| std::io::Error::other("usb lock"))?;
    if !map.contains_key(path) {
        let port = serialport::new(path, 115200)
            .timeout(Duration::from_millis(40))
            .open()
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        map.insert(path.to_string(), port);
    }
    let port = map
        .get_mut(path)
        .ok_or_else(|| std::io::Error::other("usb port missing"))?;
    match f(port.as_mut()) {
        Ok(v) => Ok(v),
        Err(e) => {
            map.remove(path);
            Err(e)
        }
    }
}

pub fn send_usb_stream(
    path: &str,
    rec: &DeviceRecord,
    rgb: &[[u8; 3]],
    flags: u8,
) -> std::io::Result<()> {
    with_port(path, |port| {
        // V2 lamps without a hello fw must still get COBS frames. Compact USB is only for explicit 2.0.x.
        if rec.v2 && (rec.fw.is_empty() || uses_v21_protocol(&rec.fw)) {
            static USB_SEQ: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(1);
            let seq = USB_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed).max(1);
            let mut blob = Vec::new();
            let force_full = true;
            for datagram in crate::output::encode_or_fragment(
                &rec.id.0,
                seq,
                flags,
                rgb,
                &rec.fw,
                true,
                force_full,
            ) {
                crate::output::note_tx(datagram.len());
                blob.extend_from_slice(&cobs_encode(&datagram));
            }
            crate::output::note_tx_frame();
            port.write_all(&blob)?;
            return Ok(());
        }
        crate::output::note_tx_frame();
        send_usb_frame(port, rec.id.0.as_str(), rgb)
    })
}

#[derive(Clone, Debug)]
pub struct UsbHit {
    pub id: String,
    pub port: String,
    pub v2: bool,
    pub fw: String,
    pub led_count: u16,
    pub legacy_id: Option<String>,
}

pub fn spawn_scan_loop(engine: Arc<Engine>) {
    tokio::task::spawn_blocking(move || scan_loop(engine));
}

fn scan_loop(engine: Arc<Engine>) {
    let mut known: HashSet<String> = HashSet::new();
    loop {
        let ports = serialport::available_ports().unwrap_or_default();
        let mut present = HashSet::new();
        for p in ports {
            present.insert(p.port_name.clone());
            if known.contains(&p.port_name) {
                continue;
            }
            let already_open = usb_ports()
                .lock()
                .map(|m| m.contains_key(&p.port_name))
                .unwrap_or(false);
            if already_open {
                known.insert(p.port_name);
                continue;
            }
            if let Some(hit) = probe_port(&p.port_name) {
                let path = p.port_name.clone();
                let eng = engine.clone();
                tokio::runtime::Handle::current().block_on(async move {
                    eng.attach_usb_hit(hit, path).await;
                });
                known.insert(p.port_name);
            }
        }
        let gone: Vec<String> = known.difference(&present).cloned().collect();
        for path in gone {
            known.remove(&path);
            let eng = engine.clone();
            tokio::runtime::Handle::current().block_on(async move {
                eng.detach_usb(&path).await;
            });
        }
        std::thread::sleep(Duration::from_millis(700));
    }
}

pub fn scan_all_ports() -> Vec<UsbHit> {
    let ports = serialport::available_ports().unwrap_or_default();
    let handles: Vec<_> = ports
        .into_iter()
        .map(|p| {
            let name = p.port_name;
            std::thread::spawn(move || probe_port_timeout(&name))
        })
        .collect();
    handles
        .into_iter()
        .filter_map(|h| h.join().ok().flatten())
        .collect()
}

fn probe_port_timeout(name: &str) -> Option<UsbHit> {
    let (tx, rx) = std::sync::mpsc::channel();
    let port_name = name.to_string();
    std::thread::spawn(move || {
        let _ = tx.send(probe_port(&port_name));
    });
    rx.recv_timeout(Duration::from_millis(900)).ok().flatten()
}

fn probe_port(name: &str) -> Option<UsbHit> {
    let mut port = serialport::new(name, 115200)
        .timeout(Duration::from_millis(220))
        .open()
        .ok()?;
    let _ = port.write_all(&[0xAA]);
    let _ = port.flush();
    let mut buf = [0u8; 512];
    let n = port.read(&mut buf).unwrap_or(0);
    let saw_bb = n > 0 && buf[..n].contains(&0xBB);
    let hello = b"{\"op\":\"hello\"}\n";
    let _ = port.write_all(hello);
    let _ = port.flush();
    std::thread::sleep(Duration::from_millis(80));
    let n2 = if n < buf.len() {
        port.read(&mut buf[n..]).unwrap_or(0)
    } else {
        0
    };
    let total = (n + n2).min(buf.len());
    if total == 0 && !saw_bb {
        return None;
    }
    let text = String::from_utf8_lossy(&buf[..total]);
    let id = parse_device_id(&text).or_else(|| {
        if saw_bb {
            Some(format!(
                "usb-{}",
                name.replace('\\', "").replace('.', "").replace(':', "")
            ))
        } else {
            None
        }
    })?;
    let v2 = id.starts_with("al-") || text.contains("ALV2") || text.contains("\"v2\"");
    let fw = parse_json_str(&text, "fw").unwrap_or_else(|| {
        if v2 {
            String::new()
        } else {
            "legacy".into()
        }
    });
    let led_count = parse_json_u16(&text, "led_count")
        .or_else(|| parse_json_u16(&text, "leds"))
        .map(|n| ambilight_core::sanitize_led_count(n as i64))
        .unwrap_or(0);
    let legacy_id = parse_json_str(&text, "legacy")
        .or_else(|| parse_json_str(&text, "legacy_id"))
        .or_else(|| ambilight_core::legacy_id_from_v2(&id));
    Some(UsbHit {
        id,
        port: name.to_string(),
        v2,
        fw,
        led_count,
        legacy_id,
    })
}

fn parse_device_id(text: &str) -> Option<String> {
    if let Some(idx) = text.find("al-") {
        let id: String = text[idx..]
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '-')
            .collect();
        if id.len() >= 11 {
            return Some(id);
        }
    }
    if let Some(v) = json_slice(text) {
        if let Some(id) = v.get("id").and_then(|x| x.as_str()) {
            return Some(id.to_string());
        }
    }
    None
}

fn json_slice(text: &str) -> Option<serde_json::Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(&text[start..=end]).ok()
}

fn parse_json_str(text: &str, key: &str) -> Option<String> {
    json_slice(text)?
        .get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
}

fn parse_json_u16(text: &str, key: &str) -> Option<u16> {
    json_slice(text)?
        .get(key)
        .and_then(|x| x.as_u64())
        .map(|n| n as u16)
}

#[allow(dead_code)]
pub fn send_usb_frame(port: &mut dyn SerialPort, device_id: &str, rgb: &[[u8; 3]]) -> std::io::Result<()> {
    let _ = device_id;
    let count = rgb.len() as u16;
    let mut frame = Vec::with_capacity(6 + rgb.len() * 3);
    frame.extend_from_slice(b"AL");
    frame.extend_from_slice(&0u16.to_be_bytes());
    frame.extend_from_slice(&count.to_be_bytes());
    for px in rgb {
        frame.extend_from_slice(px);
    }
    port.write_all(&frame)?;
    port.flush()?;
    let _ = now_ms();
    Ok(())
}

pub fn send_usb_json(port_name: &str, payload: &str) -> std::io::Result<String> {
    with_port(port_name, |port| {
        let mut line = payload.trim().to_string();
        if !line.ends_with('\n') {
            line.push('\n');
        }
        port.write_all(line.as_bytes())?;
        port.flush()?;
        std::thread::sleep(Duration::from_millis(80));
        let mut buf = [0u8; 512];
        let n = port.read(&mut buf).unwrap_or(0);
        Ok(String::from_utf8_lossy(&buf[..n]).into_owned())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usb_hello_reads_leds_alias() {
        let text = r#"{"op":"hello","id":"al-d4cbada4","legacy":"AFCBADA4","fw":"2.0.0","leds":120}"#;
        let n = parse_json_u16(text, "led_count")
            .or_else(|| parse_json_u16(text, "leds"))
            .map(|v| ambilight_core::sanitize_led_count(v as i64))
            .unwrap_or(0);
        assert_eq!(n, 120);
    }

    #[test]
    fn usb_hello_rejects_zero_and_max_buffer() {
        assert_eq!(ambilight_core::sanitize_led_count(0), 0);
        assert_eq!(ambilight_core::sanitize_led_count(2000), 0);
        assert_eq!(ambilight_core::sanitize_led_count(-5), 0);
        assert_eq!(ambilight_core::sanitize_led_count(120), 120);
    }

    #[test]
    fn v2_usb_without_hello_fw_does_not_assume_2_0_0() {
        let text = "\u{00bb}ALV2 al-d4cbada4\n";
        assert!(parse_json_str(text, "fw").is_none());
        let v2 = text.contains("ALV2");
        let fw = parse_json_str(text, "fw").unwrap_or_else(|| {
            if v2 {
                String::new()
            } else {
                "legacy".into()
            }
        });
        assert!(fw.is_empty());
        assert!(ambilight_core::stream::uses_v21_protocol("2.3.0"));
        assert!(!ambilight_core::stream::uses_v21_protocol("2.0.0"));
    }
}
