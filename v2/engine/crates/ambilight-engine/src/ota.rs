use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ambilight_core::legacy::{legacy_ota_fits, ota_http_payload, LEGACY_OTA_SLOT_BYTES};
use axum::body::Body;
use axum::http::{header, StatusCode};
use axum::response::Response;
use axum::routing::get;
use axum::Router;
use serde::Serialize;
use tokio::sync::Mutex;

use crate::config;
use crate::runtime::Engine;

pub const OTA_HTTP_PORT: u16 = 17821;
const BIN_NAME: &str = "ambilight_v2.bin";

#[derive(Clone, Debug, Serialize)]
pub struct OtaStatus {
    pub ok: bool,
    pub status: String,
    pub usb_fallback: bool,
    pub bytes: u64,
    pub slot_bytes: u64,
    pub url: Option<String>,
    pub ip: Option<String>,
    pub message: String,
    pub ota_ok: Option<String>,
}

impl Default for OtaStatus {
    fn default() -> Self {
        Self {
            ok: false,
            status: "idle".into(),
            usb_fallback: false,
            bytes: 0,
            slot_bytes: LEGACY_OTA_SLOT_BYTES,
            url: None,
            ip: None,
            message: String::new(),
            ota_ok: None,
        }
    }
}

pub struct OtaState {
    pub last: Mutex<OtaStatus>,
}

impl Default for OtaState {
    fn default() -> Self {
        Self {
            last: Mutex::new(OtaStatus::default()),
        }
    }
}

pub fn find_firmware_bin() -> Option<PathBuf> {
    let mut cands = Vec::new();
    if let Ok(p) = std::env::var("AMBILIGHT_V2_BIN") {
        cands.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            cands.push(dir.join(BIN_NAME));
        }
    }
    cands.push(config::config_dir().join(BIN_NAME));
    if let Ok(cwd) = std::env::current_dir() {
        cands.push(cwd.join(BIN_NAME));
        cands.push(cwd.join("firmware").join("build").join(BIN_NAME));
        cands.push(cwd.join("..").join("firmware").join("build").join(BIN_NAME));
        cands.push(
            cwd.join("..")
                .join("..")
                .join("firmware")
                .join("build")
                .join(BIN_NAME),
        );
        cands.push(
            cwd.join("..")
                .join("..")
                .join("..")
                .join("firmware")
                .join("build")
                .join(BIN_NAME),
        );
    }
    cands.into_iter().find(|p| p.is_file())
}

pub fn lan_ipv4() -> Option<Ipv4Addr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(v) if !v.is_loopback() && !v.is_unspecified() => Some(v),
        _ => None,
    }
}

fn lamp_reachable(ip: &str) -> bool {
    let Ok(addr) = format!("{ip}:80").parse::<SocketAddr>() else {
        return false;
    };
    TcpStream::connect_timeout(&addr, Duration::from_millis(800)).is_ok()
        || {
            let Ok(udp) = format!("{ip}:4210").parse::<SocketAddr>() else {
                return false;
            };
            UdpSocket::bind("0.0.0.0:0")
                .and_then(|s| {
                    s.set_write_timeout(Some(Duration::from_millis(400)))?;
                    s.send_to(b"DISCOVER_ESP32", udp)?;
                    Ok(())
                })
                .is_ok()
        }
}

pub fn spawn_http_server() {
    tokio::spawn(async move {
        let app = Router::new().route("/ambilight_v2.bin", get(serve_bin));
        let addr = SocketAddr::from(([0, 0, 0, 0], OTA_HTTP_PORT));
        match tokio::net::TcpListener::bind(addr).await {
            Ok(listener) => {
                tracing::info!(%addr, "legacy OTA HTTP listening");
                let _ = axum::serve(listener, app).await;
            }
            Err(e) => tracing::warn!("legacy OTA HTTP bind {addr}: {e}"),
        }
    });
}

async fn serve_bin() -> Response {
    let Some(path) = find_firmware_bin() else {
        return Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::from("firmware missing"))
            .unwrap();
    };
    match std::fs::read(&path) {
        Ok(bytes) => Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes))
            .unwrap(),
        Err(_) => Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .body(Body::from("firmware unreadable"))
            .unwrap(),
    }
}

fn usb_msg(reason: &str) -> String {
    format!(
        "{reason} Flash over USB: hold BOOT, connect USB, then flash ambilight_v2.bin. Do not erase NVS unless you intend to reset Wi-Fi."
    )
}

pub async fn run_legacy_ota(engine: Arc<Engine>, device_id: Option<String>) -> OtaStatus {
    let devices = engine.registry.lock().await.list();
    let target = pick_legacy_target(&devices, device_id.as_deref());

    let Some(dev) = target else {
        let legacy_n = devices.iter().filter(|d| !d.v2).count();
        let message = if legacy_n > 1 {
            "Multiple legacy lamps found. Open Devices and use Upgrade firmware on the USB lamp AFCBADA4, not the other lamp.".into()
        } else {
            usb_msg("No legacy lamp found on the network.")
        };
        return finish(
            &engine,
            OtaStatus {
                status: if legacy_n > 1 { "ambiguous".into() } else { "no_device".into() },
                usb_fallback: true,
                message,
                ..OtaStatus::default()
            },
        )
        .await;
    };
    if dev.v2 {
        return finish(
            &engine,
            OtaStatus {
                status: "already_v2".into(),
                ip: dev.ip.clone(),
                message: "This lamp already reports V2 firmware.".into(),
                ..OtaStatus::default()
            },
        )
        .await;
    }
    let Some(ip) = dev.ip.clone().filter(|s| !s.is_empty()) else {
        return finish(
            &engine,
            OtaStatus {
                status: "no_ip".into(),
                usb_fallback: true,
                message: usb_msg("Legacy lamp has no IP."),
                ..OtaStatus::default()
            },
        )
        .await;
    };

    let Some(path) = find_firmware_bin() else {
        return finish(
            &engine,
            OtaStatus {
                status: "missing_bin".into(),
                usb_fallback: true,
                ip: Some(ip),
                message: usb_msg("V2 firmware image ambilight_v2.bin was not found next to the engine."),
                ..OtaStatus::default()
            },
        )
        .await;
    };
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let plan = legacy_ota_fits(bytes);
    if !plan.fits {
        return finish(
            &engine,
            OtaStatus {
                status: "too_large".into(),
                usb_fallback: true,
                bytes,
                slot_bytes: plan.slot_bytes,
                ip: Some(ip),
                message: usb_msg(&format!(
                    "Image is {bytes} B, old OTA slot is {} B.",
                    plan.slot_bytes
                )),
                ..OtaStatus::default()
            },
        )
        .await;
    }

    if !lamp_reachable(&ip) {
        return finish(
            &engine,
            OtaStatus {
                status: "unreachable".into(),
                usb_fallback: true,
                bytes,
                ip: Some(ip.clone()),
                message: usb_msg(&format!("Lamp {ip} is unreachable on HTTP/UDP.")),
                ..OtaStatus::default()
            },
        )
        .await;
    }

    let Some(lan) = lan_ipv4() else {
        return finish(
            &engine,
            OtaStatus {
                status: "no_lan".into(),
                usb_fallback: true,
                bytes,
                ip: Some(ip),
                message: usb_msg("PC has no LAN IPv4 address for the lamp to download from."),
                ..OtaStatus::default()
            },
        )
        .await;
    };

    let url = format!("http://{lan}:{OTA_HTTP_PORT}/{BIN_NAME}");
    let Some(payload) = ota_http_payload(&url) else {
        return finish(
            &engine,
            OtaStatus {
                status: "bad_url".into(),
                usb_fallback: true,
                bytes,
                url: Some(url),
                ip: Some(ip),
                message: usb_msg("OTA URL was rejected by protocol checks."),
                ..OtaStatus::default()
            },
        )
        .await;
    };

    let send = tokio::task::spawn_blocking({
        let ip = ip.clone();
        let payload = payload.clone();
        move || send_and_wait(&ip, &payload)
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));

    match send {
        Ok(Some(ack)) => {
            finish(
                &engine,
                OtaStatus {
                    ok: true,
                    status: "ok".into(),
                    usb_fallback: false,
                    bytes,
                    url: Some(url),
                    ip: Some(ip),
                    message: format!("Lamp reported {ack}"),
                    ota_ok: Some(ack),
                    ..OtaStatus::default()
                },
            )
            .await
        }
        Ok(None) => {
            finish(
                &engine,
                OtaStatus {
                    ok: false,
                    status: "timeout".into(),
                    usb_fallback: true,
                    bytes,
                    url: Some(url.clone()),
                    ip: Some(ip),
                    message: format!(
                        "OTA_HTTP sent ({url}), but AMBILIGHT OTA_OK did not arrive in time. If the lamp did not reboot into V2, use USB flash."
                    ),
                    ..OtaStatus::default()
                },
            )
            .await
        }
        Err(e) => {
            finish(
                &engine,
                OtaStatus {
                    status: "send_failed".into(),
                    usb_fallback: true,
                    bytes,
                    url: Some(url),
                    ip: Some(ip),
                    message: usb_msg(&format!("UDP send failed: {e}")),
                    ..OtaStatus::default()
                },
            )
            .await
        }
    }
}

async fn finish(engine: &Engine, status: OtaStatus) -> OtaStatus {
    *engine.ota.last.lock().await = status.clone();
    status
}

fn device_matches_id(d: &ambilight_core::DeviceRecord, id: &str) -> bool {
    ambilight_core::ids_same_board(&d.id.0, id)
        || d.legacy_id
            .as_deref()
            .is_some_and(|legacy| ambilight_core::ids_same_board(legacy, id))
}

fn pick_legacy_target(
    devices: &[ambilight_core::DeviceRecord],
    device_id: Option<&str>,
) -> Option<ambilight_core::DeviceRecord> {
    if let Some(id) = device_id.filter(|s| !s.is_empty()) {
        return devices.iter().find(|d| device_matches_id(d, id)).cloned();
    }
    let usb_legacy: Vec<_> = devices
        .iter()
        .filter(|d| !d.v2 && d.usb_path.as_ref().is_some_and(|p| !p.is_empty()))
        .cloned()
        .collect();
    if usb_legacy.len() == 1 {
        return Some(usb_legacy[0].clone());
    }
    let legacy: Vec<_> = devices.iter().filter(|d| !d.v2).cloned().collect();
    if legacy.len() == 1 {
        return Some(legacy[0].clone());
    }
    None
}

fn send_and_wait(ip: &str, payload: &str) -> Result<Option<String>, String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
    sock.set_read_timeout(Some(Duration::from_millis(400)))
        .map_err(|e| e.to_string())?;
    let dest: SocketAddr = format!("{ip}:4210")
        .parse()
        .map_err(|e: std::net::AddrParseError| e.to_string())?;
    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    let mut next_send = std::time::Instant::now();
    let mut sends = 0u8;
    let mut buf = [0u8; 256];
    while std::time::Instant::now() < deadline {
        if sends < 3 && std::time::Instant::now() >= next_send {
            sock.send_to(payload.as_bytes(), dest)
                .map_err(|e| e.to_string())?;
            sends += 1;
            next_send = std::time::Instant::now() + Duration::from_secs(8);
        }
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if from.ip().to_string() != ip {
                    continue;
                }
                let text = String::from_utf8_lossy(&buf[..n]);
                if text.contains("AMBILIGHT OTA_OK") {
                    return Ok(Some(text.trim().to_string()));
                }
            }
            Err(_) => continue,
        }
    }
    Ok(None)
}

#[allow(dead_code)]
pub fn firmware_path_display() -> String {
    find_firmware_bin()
        .as_deref()
        .map(Path::display)
        .map(|d| d.to_string())
        .unwrap_or_else(|| BIN_NAME.into())
}
