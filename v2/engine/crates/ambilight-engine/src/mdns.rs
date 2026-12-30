use std::sync::Arc;

use ambilight_core::protocol::{Beacon, DeviceId};
use mdns_sd::{ServiceDaemon, ServiceEvent};

use crate::runtime::Engine;

pub fn spawn_browse(engine: Arc<Engine>) {
    tokio::task::spawn_blocking(move || {
        let Ok(daemon) = ServiceDaemon::new() else {
            tracing::warn!("mDNS daemon failed");
            return;
        };
        let Ok(rx) = daemon.browse("_ambilight-v2._udp.local.") else {
            tracing::warn!("mDNS browse failed");
            return;
        };
        while let Ok(ev) = rx.recv() {
            if let ServiceEvent::ServiceResolved(info) = ev {
                let id = info
                    .get_property_val_str("id")
                    .unwrap_or("")
                    .to_string();
                if id.is_empty() {
                    continue;
                }
                let ip = info
                    .get_addresses()
                    .iter()
                    .find(|a| a.is_ipv4())
                    .map(|a| a.to_string())
                    .unwrap_or_default();
                let fw = info
                    .get_property_val_str("fw")
                    .unwrap_or("2.0.0")
                    .to_string();
                let beacon = Beacon {
                    id: DeviceId::new(id),
                    legacy_id: info.get_property_val_str("legacy").map(|s| s.to_string()),
                    fw,
                    led_count: 0,
                    ip,
                    rssi: 0,
                    v2: true,
                };
                let eng = engine.clone();
                tokio::runtime::Handle::current().block_on(async move {
                    eng.upsert_resolved(beacon).await;
                });
            }
        }
    });
}
