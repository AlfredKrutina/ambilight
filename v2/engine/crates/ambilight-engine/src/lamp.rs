use std::time::Duration;

use ambilight_core::device::DeviceRecord;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio_tungstenite::tungstenite::Message;

use crate::usb;

pub async fn send_lamp_op(rec: &DeviceRecord, op: Value) -> bool {
    let payload = op.to_string();
    if let Some(ip) = rec.ip.as_deref().filter(|s| !s.is_empty()) {
        if send_ws(ip, &payload).await {
            return true;
        }
        if send_http_cmd(ip, &op).await {
            return true;
        }
    }
    if let Some(path) = rec.usb_path.as_deref() {
        let path = path.to_string();
        let body = payload.clone();
        let usb_ok = tokio::task::spawn_blocking(move || usb::send_usb_json(&path, &body).is_ok())
            .await
            .unwrap_or(false);
        if usb_ok {
            return true;
        }
    }
    false
}

pub async fn set_lamp_led_count(rec: &DeviceRecord, count: u16) -> bool {
    set_lamp_led_count_verified(rec, count).await == Some(count)
}

pub async fn set_lamp_led_count_verified(rec: &DeviceRecord, count: u16) -> Option<u16> {
    let payload = json!({"op": "leds", "v": count}).to_string();
    if let Some(path) = rec.usb_path.as_deref().filter(|s| !s.is_empty()) {
        let path = path.to_string();
        let body = payload.clone();
        if let Ok(Ok(text)) = tokio::task::spawn_blocking(move || usb::send_usb_json(&path, &body)).await
        {
            if let Some(n) = parse_ack_led_count(&text) {
                return Some(n);
            }
        }
    }
    if let Some(ip) = rec.ip.as_deref().filter(|s| !s.is_empty()) {
        if let Some(n) = send_http_cmd_ack(ip, &json!({"op": "leds", "v": count})).await {
            return Some(n);
        }
        if send_ws(ip, &payload).await {
            if let Some(st) = fetch_status(rec).await {
                return st
                    .get("led_count")
                    .and_then(|x| x.as_u64())
                    .map(|n| n as u16);
            }
        }
    }
    None
}

fn parse_ack_led_count(text: &str) -> Option<u16> {
    let v: Value = serde_json::from_str(text.trim()).ok().or_else(|| {
        text.lines()
            .rev()
            .find_map(|line| serde_json::from_str::<Value>(line.trim()).ok())
    })?;
    v.get("led_count")
        .or_else(|| v.get("leds"))
        .and_then(|x| x.as_u64())
        .map(|n| n as u16)
        .filter(|n| *n >= 1 && *n <= 1000)
}

async fn send_http_cmd_ack(ip: &str, op: &Value) -> Option<u16> {
    let url = format!("http://{ip}/api/cmd");
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
        .ok()?;
    let resp = client.post(url).json(op).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v = resp.json::<Value>().await.ok()?;
    v.get("led_count")
        .and_then(|x| x.as_u64())
        .map(|n| n as u16)
}

pub async fn identify_lamp(rec: &DeviceRecord) -> bool {
    send_lamp_op(rec, json!({"op": "identify"})).await
}

pub async fn calibration_count(rec: &DeviceRecord, count: u16) -> bool {
    send_lamp_op(rec, json!({"op": "calibrate", "v": count})).await
}

pub async fn calibration_exit(rec: &DeviceRecord) -> bool {
    send_lamp_op(rec, json!({"op": "calibrate", "v": 0})).await
}

pub async fn set_firmware_owner_block(rec: &DeviceRecord, on: bool) -> bool {
    send_lamp_op(rec, json!({"op": "override", "v": if on { 1 } else { 0 }})).await
}

pub async fn fetch_status(rec: &DeviceRecord) -> Option<Value> {
    if let Some(ip) = rec.ip.as_deref().filter(|s| !s.is_empty()) {
        let url = format!("http://{ip}/api/status");
        if let Ok(client) = reqwest::Client::builder()
            .timeout(Duration::from_millis(400))
            .build()
        {
            if let Ok(resp) = client.get(url).send().await {
                if let Ok(v) = resp.json().await {
                    return Some(v);
                }
            }
        }
    }
    let path = rec.usb_path.as_deref().filter(|s| !s.is_empty())?;
    let path = path.to_string();
    let text = tokio::task::spawn_blocking(move || usb::send_usb_json(&path, "{\"op\":\"hello\"}"))
        .await
        .ok()?
        .ok()?;
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(&text[start..=end]).ok()
}

async fn send_ws(ip: &str, payload: &str) -> bool {
    let url = format!("ws://{ip}/ws");
    let Ok(Ok((mut ws, _))) = tokio::time::timeout(
        Duration::from_millis(800),
        tokio_tungstenite::connect_async(&url),
    )
    .await
    else {
        return false;
    };
    if ws.send(Message::Text(payload.to_string())).await.is_err() {
        return false;
    }
    let _ = tokio::time::timeout(Duration::from_millis(500), ws.next()).await;
    let _ = ws.close(None).await;
    true
}

async fn send_http_cmd(ip: &str, op: &Value) -> bool {
    let url = format!("http://{ip}/api/cmd");
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_millis(800))
        .build()
    else {
        return false;
    };
    client
        .post(url)
        .json(op)
        .send()
        .await
        .map(|r| r.status().is_success())
        .unwrap_or(false)
}
