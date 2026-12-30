#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod config;
mod discovery;
mod lamp;
mod ha;
mod mdns;
mod ota;
mod output;
mod runtime;
mod singleton;
mod sim;
mod usb;

use std::net::SocketAddr;
use std::sync::Arc;

use tracing_subscriber::EnvFilter;

use crate::runtime::Engine;

fn rotate_log_if_needed(path: &std::path::Path) {
    const MAX_BYTES: u64 = 4 * 1024 * 1024;
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() < MAX_BYTES {
        return;
    }
    let p1 = path.with_extension("log.1");
    let p2 = path.with_extension("log.2");
    let p3 = path.with_extension("log.3");
    let _ = std::fs::remove_file(&p3);
    let _ = std::fs::rename(&p2, &p3);
    let _ = std::fs::rename(&p1, &p2);
    let _ = std::fs::rename(path, &p1);
}

fn init_tracing() -> anyhow::Result<()> {
    let filter = EnvFilter::from_default_env().add_directive("info".parse()?);
    std::fs::create_dir_all(config::config_dir())?;
    std::fs::create_dir_all(config::log_dir())?;
    rotate_log_if_needed(&config::log_path());
    #[cfg(not(debug_assertions))]
    {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(config::log_path())?;
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_writer(std::sync::Mutex::new(file))
            .init();
    }
    #[cfg(debug_assertions)]
    {
        tracing_subscriber::fmt().with_env_filter(filter).init();
    }
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing()?;

    let args: Vec<String> = std::env::args().collect();
    let minimized = args.iter().any(|a| a == "--minimized");
    let sim = args.iter().any(|a| a == "--sim");
    let _guard = singleton::acquire()?;

    let engine = Arc::new(Engine::new(sim));
    engine.bootstrap().await;
    crate::ota::spawn_http_server();

    let app = api::router(engine.clone());
    let addr = SocketAddr::from(([127, 0, 0, 1], 17820));
    tracing::info!(%addr, minimized, sim, "engine HTTP listening");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    tokio::select! {
        result = axum::serve(listener, app) => {
            result?;
        }
        _ = tokio::signal::ctrl_c() => {}
    }
    ambilight_desktop::shutdown_overlay();
    Ok(())
}
