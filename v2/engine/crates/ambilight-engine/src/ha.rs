use std::sync::{Arc, Mutex as StdMutex};
use std::time::Duration;

use ambilight_core::ha::{HaHandoff, HomeState};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::config;
use crate::runtime::Engine;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct HaConfig {
    pub url: String,
    pub token: String,
    pub entity: String,
}

pub struct HaClient {
    pub cfg: StdMutex<HaConfig>,
    pub handoff: Mutex<HaHandoff>,
}

impl HaClient {
    #[allow(dead_code)]
    pub fn from_env() -> Self {
        Self::load()
    }

    pub fn load() -> Self {
        Self {
            cfg: StdMutex::new(config::load_ha()),
            handoff: Mutex::new(HaHandoff::default()),
        }
    }

    pub fn snapshot(&self) -> HaConfig {
        self.cfg.lock().map(|g| g.clone()).unwrap_or_default()
    }

    pub fn configured(&self) -> bool {
        let cfg = self.snapshot();
        !cfg.url.is_empty() && !cfg.token.is_empty()
    }

    pub fn apply(&self, url: String, token: Option<String>, entity: String) {
        if let Ok(mut cfg) = self.cfg.lock() {
            cfg.url = url;
            if let Some(t) = token {
                cfg.token = t;
            }
            if !entity.is_empty() {
                cfg.entity = entity;
            }
        }
    }
}

pub fn spawn(engine: Arc<Engine>) {
    tokio::spawn(async move {
        loop {
            if engine.ha.configured() {
                if let Err(e) = sync_once(&engine).await {
                    tracing::debug!("HA sync: {e}");
                    engine.ha.handoff.lock().await.mark_offline();
                }
            } else {
                engine.ha.handoff.lock().await.mark_offline();
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    });
}

async fn sync_once(engine: &Engine) -> anyhow::Result<()> {
    let cfg = engine.ha.snapshot();
    let url = format!(
        "{}/api/states/{}",
        cfg.url.trim_end_matches('/'),
        cfg.entity
    );
    let client = reqwest::Client::new();
    let resp = client.get(url).bearer_auth(&cfg.token).send().await?;
    if !resp.status().is_success() {
        anyhow::bail!("HA HTTP {}", resp.status());
    }
    let v: serde_json::Value = resp.json().await?;
    let state = v.get("state").and_then(|s| s.as_str()).unwrap_or("off");
    let bri = v
        .pointer("/attributes/brightness")
        .and_then(|b| b.as_u64())
        .map(|b| ((b * 100) / 255) as u8)
        .unwrap_or(40);
    let rgb = v
        .pointer("/attributes/rgb_color")
        .and_then(|c| c.as_array())
        .cloned()
        .unwrap_or_default();
    let st = HomeState {
        power: state != "off",
        bri,
        r: rgb.first().and_then(|x| x.as_u64()).unwrap_or(255) as u8,
        g: rgb.get(1).and_then(|x| x.as_u64()).unwrap_or(180) as u8,
        b: rgb.get(2).and_then(|x| x.as_u64()).unwrap_or(50) as u8,
    };
    let mut h = engine.ha.handoff.lock().await;
    h.mark_online();
    h.apply_ha_command(st.clone());
    let sleeping = h.sleeping();
    drop(h);
    if !sleeping
        && engine
            .active_owner()
            .await
            .allows(ambilight_core::owner::LeaseOwner::Ha)
    {
        *engine.power.lock().await = st.power;
        *engine.brightness.lock().await = st.bri;
        engine.bump_epoch();
    }
    Ok(())
}

pub async fn publish_online(engine: &Engine) {
    engine.ha.handoff.lock().await.mark_online();
}
