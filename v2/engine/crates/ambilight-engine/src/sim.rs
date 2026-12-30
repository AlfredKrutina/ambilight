use tokio::net::UdpSocket;

/// Two fake V2 beacons on localhost ports so the registry can be exercised
/// without hardware.
pub fn spawn_fake_devices() {
    tokio::spawn(async move {
        fake_beacon(42121, "ALV2|al-aaaabbbb|AFAABBBB|2.0.0|60|127.0.0.1|-30").await;
    });
    tokio::spawn(async move {
        fake_beacon(42122, "ALV2|al-ccccdddd|AFCCDDDD|2.0.0|12|127.0.0.1|-48").await;
    });
}

async fn fake_beacon(src_port: u16, payload: &'static str) {
    let sock = match UdpSocket::bind(("127.0.0.1", src_port)).await {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!("sim bind {src_port}: {e}");
            return;
        }
    };
    loop {
        let _ = sock.send_to(payload.as_bytes(), "127.0.0.1:4212").await;
        tokio::time::sleep(std::time::Duration::from_millis(800)).await;
    }
}
