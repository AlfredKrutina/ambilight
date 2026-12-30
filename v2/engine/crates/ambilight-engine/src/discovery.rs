use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::net::UdpSocket;

use crate::runtime::Engine;

static LEGACY_SOCK: OnceLock<Arc<UdpSocket>> = OnceLock::new();

pub async fn listen_loop(engine: Arc<Engine>) {
    let v2 = bind_broadcast("0.0.0.0:4212").await;
    let legacy = bind_broadcast("0.0.0.0:4210").await;
    if v2.is_none() {
        tracing::warn!("bind 4212 failed");
    }
    if let Some(s) = &legacy {
        let _ = LEGACY_SOCK.set(s.clone());
        let _ = s.send_to(b"DISCOVER_ESP32", "255.255.255.255:4210").await;
        let ping = s.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                let _ = ping.send_to(b"DISCOVER_ESP32", "255.255.255.255:4210").await;
            }
        });
    } else {
        tracing::warn!("bind 4210 failed");
    }

    let mut buf_v2 = [0u8; 512];
    let mut buf_legacy = [0u8; 512];
    loop {
        tokio::select! {
            res = async {
                if let Some(s) = &v2 {
                    s.recv_from(&mut buf_v2).await
                } else {
                    std::future::pending().await
                }
            } => {
                if let Ok((n, addr)) = res {
                    if let Ok(text) = std::str::from_utf8(&buf_v2[..n]) {
                        engine.upsert_beacon(text, &addr.ip().to_string(), false).await;
                    }
                }
            }
            res = async {
                if let Some(s) = &legacy {
                    s.recv_from(&mut buf_legacy).await
                } else {
                    std::future::pending().await
                }
            } => {
                if let Ok((n, addr)) = res {
                    if let Ok(text) = std::str::from_utf8(&buf_legacy[..n]) {
                        engine.upsert_beacon(text, &addr.ip().to_string(), true).await;
                    }
                }
            }
        }
    }
}

async fn bind_broadcast(addr: &str) -> Option<Arc<UdpSocket>> {
    match UdpSocket::bind(addr).await {
        Ok(s) => {
            let _ = s.set_broadcast(true);
            Some(Arc::new(s))
        }
        Err(e) => {
            tracing::warn!("bind {addr}: {e}");
            None
        }
    }
}

async fn legacy_sock() -> Option<Arc<UdpSocket>> {
    if let Some(s) = LEGACY_SOCK.get() {
        return Some(s.clone());
    }
    let s = bind_broadcast("0.0.0.0:4210").await?;
    let _ = LEGACY_SOCK.set(s.clone());
    Some(s)
}

pub async fn ping_discover(manual_ip: Option<&str>) {
    let Some(sock) = legacy_sock().await else {
        return;
    };
    let _ = sock.send_to(b"DISCOVER_ESP32", "255.255.255.255:4210").await;
    if let Some(ip) = manual_ip {
        let ip = ip.trim();
        if !ip.is_empty() {
            let dest = format!("{ip}:4210");
            let _ = sock.send_to(b"DISCOVER_ESP32", dest).await;
        }
    }
}

/// If listen_loop could not bind 4210, bind now and keep receiving PONGs.
pub async fn ensure_legacy_listener(engine: Arc<Engine>) {
    if LEGACY_SOCK.get().is_some() {
        return;
    }
    let Some(sock) = bind_broadcast("0.0.0.0:4210").await else {
        return;
    };
    if LEGACY_SOCK.set(sock.clone()).is_err() {
        return;
    }
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        loop {
            if let Ok((n, addr)) = sock.recv_from(&mut buf).await {
                if let Ok(text) = std::str::from_utf8(&buf[..n]) {
                    engine.upsert_beacon(text, &addr.ip().to_string(), true).await;
                }
            }
        }
    });
}
