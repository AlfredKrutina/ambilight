# Firmware V2 build report

Date: 2026-12-30  
Project: `v2/firmware/`  
IDF: local ESP-IDF **v5.5.0** (`C:\Users\alfid\esp\esp-idf`), Python env `idf5.5_py3.11_env`  
Docker `espressif/idf:v5.5.1` was not used (Docker Desktop engine was not running).

## Result

`idf.py set-target esp32c3` and `idf.py build` succeeded.

| Item | Value |
| --- | --- |
| Target | ESP32-C3 |
| Flash | 4 MB |
| App binary | `build/ambilight_v2.bin` |
| Binary size | **1,137,808 bytes** (`0x115c90`) |
| Smallest app partition | **1,966,080 bytes** (`0x1e0000`) |
| Headroom | 828,272 bytes (**42% free**) |
| Fits legacy OTA slot | **yes** |
| Bootloader rollback | `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y` |
| App rollback | `CONFIG_APP_ROLLBACK_ENABLE=y` |

Wireless OTA of this image onto a module that still has the **legacy partition table** is size-compatible. Rollback after a wireless app-only update still requires the **new bootloader** (USB), because the old bootloader was built with rollback disabled. See `LEGACY_COMPAT.md`.

Nothing was flashed. No NVS erase. No `idf.py flash`.

## What the image contains

- `device_id` from eFuse MAC: `al-xxxxxxxx` (never from IP). Legacy HA id `AFxxxxxx` kept for MQTT topics.
- Dual A/B OTA partitions identical to legacy offsets/sizes.
- 60 s pending-verify timer; `esp_ota_mark_app_valid_cancel_rollback()` after successful init.
- One-time NVS migrate `storage` → `alv2` without erasing the legacy namespace.
- STA-only Wi-Fi, `WIFI_PS_NONE`, backoff 2-4-8-15-30 s + jitter, stack reset every 8 fails. No SoftAP.
- Boot: LED clear, settle, cosine+gamma fade ~2 s, low brightness. Safe mode after 3 crash resets.
- Discovery: mDNS `_ambilight-v2._udp.local` + UDP beacon port **4212** (`ALV2|id|legacy|fw|leds|ip|rssi`).
- Control: HTTP `GET /api/status` + WebSocket `/ws` (on/off, bri, color, mode, seq, telemetry).
- Stream: UDP **4048** DDP or compact `AL` frames; 2.5 s timeout → fade to last home state.
- USB-Serial-JTAG concurrent with Wi-Fi; legacy `0xAA`/`0xBB` ping plus V2 JSON / `AL` frames.
- HA MQTT bridge on legacy topics, ONLINE/LWT, ping-pong guard, `last_home_state` in NVS `h_*`.

## Not verified on hardware

- LED output, USB enumeration, Wi-Fi join, MQTT, OTA swap, rollback reboot.
- First real ESP32-C3 test waits for explicit user consent and a COM port.
