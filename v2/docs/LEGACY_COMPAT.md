# Legacy compatibility (Phase 0 audit)

Read-only audit of the existing tree. All facts below were verified in source
files on 2026-12-30. Legacy firmware lives at:

`led_strip_monitor_pokus - Copy/esp32c3_lamp_firmware/`

CMake project name is `ambilight_esp32c6` (`CMakeLists.txt` line 11) even though
the chip is ESP32-C3. App version string is `PROJECT_VER "1.13.0"`.
ESP-IDF init version in `sdkconfig`: `CONFIG_IDF_INIT_VERSION="5.5.0"`.
CI image: `espressif/idf:v5.5.1`.

---

## 1. Target, flash, partition table

| Item | Verified value | Source |
| --- | --- | --- |
| Chip | ESP32-C3 | `sdkconfig`: `CONFIG_IDF_TARGET="esp32c3"` |
| Flash | 4 MB | `sdkconfig`: `CONFIG_ESPTOOLPY_FLASHSIZE="4MB"`; `sdkconfig.defaults` |
| Partition table | custom `partitions.csv` at offset `0x8000` | `sdkconfig` |
| Rollback | **disabled** | `sdkconfig`: `# CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE is not set` and `# CONFIG_APP_ROLLBACK_ENABLE is not set` |
| Console | UART0 115200 + secondary USB-Serial-JTAG | `sdkconfig` |

Exact `partitions.csv`:

```
nvs,      data, nvs,     0x9000,   0x6000,
phy_init, data, phy,     0xf000,   0x1000,
otadata,  data, ota,     0x10000,  0x2000,
ota_0,    app,  ota_0,   0x20000,  0x1E0000,
ota_1,    app,  ota_1,   0x200000, 0x1E0000,
```

Slot math:

- `ota_0` / `ota_1` size = `0x1E0000` = **1,966,080 bytes** each (~1.875 MiB).
- Last used address = `0x200000 + 0x1E0000` = `0x3E0000`. Remaining unused tail
  on 4 MB flash: `0x20000` (128 KiB). Dual A/B already exists.
- Current built app `build/ambilight_esp32c6.bin`: **1,251,072 bytes**
  (file size only; contents not inspected). Fits in one OTA slot with
  ~715 KiB headroom.
- `nvs` is 24 KiB (`0x6000`). Enough for Wi-Fi + MQTT + home state.

### Can V2 OTA wirelessly onto the old partition table?

**Yes, if and only if the V2 app image is ≤ 1,966,080 bytes.**

Wireless OTA on the old firmware writes the downloaded `.bin` into the inactive
OTA app slot. It does **not** rewrite:

- the partition table
- the bootloader
- `otadata` layout (already present)

Consequences for V2:

1. V2 **must keep the same partition offsets and sizes** as the table above.
   A different table (for example shrinking slots to 1.75 MiB) cannot be
   applied by wireless OTA. Changing the table requires USB flash of
   bootloader + partition table.
2. V2 app binary must stay ≤ `0x1E0000`. After `idf.py build`, compare
   `ambilight_v2.bin` size against 1,966,080.
3. Old bootloader has rollback **disabled**. After a wireless app-only OTA,
   V2 can still boot, but automatic rollback will **not** work until the
   bootloader is reflashed over USB with `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE=y`.
4. First USB flash of V2 (when the user later consents + COM port) should
   write bootloader + partition table + otadata + app so rollback is real.

V2 partition table used in `v2/firmware/partitions.csv` is therefore a copy of
the legacy table (same offsets/sizes), not a new 1.75 MiB layout.

---

## 2. Discovery, HTTP, OTA signature of OLD firmware

### Identity

- `g_device_id` = `AF` + last 3 MAC bytes, uppercase hex, e.g. `AF1A2B3C`.
  Built from `esp_wifi_get_mac(WIFI_IF_STA, mac)` (`ambilight.c` ~1307, 2888, 3089).
- mDNS hostname: `ambilight-<device_id>.local` e.g. `ambilight-AF1A2B3C.local`.
  Instance name: `Ambilight LED Controller`.
  **No mDNS service type is registered** (`lamp_restart_mdns`, ~419–434).
  Discovery in the desktop app is UDP, not mDNS browse.

### UDP port 4210

Text commands (UTF-8 datagram, no auth):

| Command | Reply / effect |
| --- | --- |
| `DISCOVER_ESP32` | `ESP32_PONG\|<mac3hex>\|Ambilight_<mac5hex>\|<ledCount>\|<fw_ver>\|0\|<temporal>\|<rej88>` |
| `IDENTIFY` | strip flashes blue 1 s |
| `RESET_WIFI` | erases NVS namespace `storage` (`nvs_erase_all`) and reboots |
| `OTA_HTTP <url>` | starts HTTPS/HTTP OTA pull of `<url>` |
| `DEBUG_REJ88 ?` / `DEBUG_REJ88 0\|1` | `DEBUG_REJ88_ACK 0\|1` |
| single byte `0xF0` | PC release / home handoff |
| `0xF1` + mode `0..2` | temporal smoothing; ACK same 2 bytes |

PONG example shape (8 fields, current FW):

```
ESP32_PONG|1a2b3c|Ambilight_3c|60|1.13.0|0|0|1
```

Parser: `ambilight_desktop/lib/services/led_discovery_service.dart`.

Binary UDP (same port 4210), USB serial has priority for 2.5 s after last
serial byte (`SERIAL_TIMEOUT_US`):

| Opcode | Layout |
| --- | --- |
| `0x02` | `[0x02, bri][R,G,B]×N` full frame from LED 0 |
| `0x03` | `[0x03, idx_hi, idx_lo, R, G, B]` single pixel |
| `0x06` | `[0x06, idx_hi, idx_lo, R,G,B,…]` chunk, no refresh |
| `0x08` | `[0x08, bri, total_hi, total_lo]` flush |

Controller lock: 2 s from last sender IP.

### HTTP (port 80, `HTTPD_DEFAULT_CONFIG`)

No authentication. No custom auth headers. `GET /api/status` is unauthenticated.

Registered URIs (`start_webserver`):

- `GET /` config HTML
- `POST /save` Wi-Fi + MQTT form
- `GET /scan`
- `GET /api/debug` → `{"reject_88":true\|false}`
- `POST /save_debug`
- `GET /api/status` → `{"rssi":<int\|null>,"uptime_s":<ulong>,"reset_reason":<int>,"led_count":<uint>}`
- captive-portal probes + `GET /*` redirect

HTTP server starts with the Wi-Fi subsystem and is restarted on GOT_IP
(`task_net_services`). Desktop probe:
`ambilight_desktop/lib/ui/quick_status_popover.dart` → `http://<ip>/api/status`.

**There is no HTTP firmware-upload endpoint.** Old OTA is pull-only.

### OTA (how V2 “Upgrade firmware” must work)

Trigger paths:

1. UDP 4210: `OTA_HTTP http://…` or `OTA_HTTP https://…`
2. MQTT: topic `alfred/devices/<id>/ota`, payload = the same URL

Validation in `ota_update.c` `ambilight_start_ota`:

- URL length 12..1300
- must start with `http://` or `https://`
- no bytes `< 0x20` or `0x7F`
- datagram length must equal `strlen` (no trailing NUL) for the UDP path
- no Authorization header, no token, no custom HTTP header

On success the lamp sends UDP text `AMBILIGHT OTA_OK <esp_app_desc.version>`
back to the sender of `OTA_HTTP`, then `esp_restart()`.

V2 one-click upgrade must therefore:

1. Detect old FW via `DISCOVER_ESP32` / `ESP32_PONG` and/or `GET /api/status`.
2. Host the V2 `.bin` on a temporary HTTP server on the PC (LAN IP reachable
   by the ESP). Prefer `http://` on LAN to avoid TLS on the old client.
3. Send UDP `OTA_HTTP http://<pc-ip>:<port>/ambilight_v2.bin`.
4. Wait for `AMBILIGHT OTA_OK …` or rediscovery.
5. Refuse if V2 binary size > 1,966,080, and show USB fallback instructions.

Do **not** send `RESET_WIFI` as part of upgrade (it wipes NVS).

---

## 3. NVS namespaces and keys (migration source)

Only one application namespace is used: **`storage`**.

Wi-Fi NVS (`nvs.net80211` etc.) is owned by ESP-IDF (`CONFIG_ESP_WIFI_NVS_ENABLED=y`)
and is separate from `storage`.

| Key | Type | Meaning | Default if missing |
| --- | --- | --- | --- |
| `ssid` | str | STA SSID | empty → SoftAP `Ambilight_Setup` |
| `pass` | str | STA password | empty |
| `m_uri` | str | MQTT broker URI | fallback read: `mqtt_uri` |
| `m_user` | str | MQTT user | fallback read: `mqtt_user` |
| `m_pass` | str | MQTT password | fallback read: `mqtt_pass` |
| `boot_count` | i32 | crash/boot-loop counter | 0 |
| `strip_max` | u16 | logical LED count | 60 (`LAMP_SAFE_DEFAULT_STRIP_LEDS`) |
| `h_pwr` | u8 | last home/HA power 0/1 | firmware default |
| `h_bri` | u8 | last home brightness 0–100 | firmware default |
| `h_r` `h_g` `h_b` | u8 | last home RGB | warm white 255,180,50 in RAM default |
| `h_welc` | u8 | welcome-when-off (read; no writer found in current sources) | 1 |
| `fw_temp` | u8 | temporal smoothing 0/1/2 | 0 |
| `dbg_rej88` | u8 | reject DHCP 192.168.88.0/24 | 1 |

There is **no** dedicated `led_count` NVS key. LED count is `strip_max`.
There is **no** calibration blob in NVS. Color order is compile-time GRB.

V2 first-boot migration (if V2 keys missing):

1. Open legacy namespace `storage`.
2. Copy `ssid`/`pass` → V2 Wi-Fi keys.
3. Copy `m_uri`/`m_user`/`m_pass` (or `mqtt_*` fallbacks) → V2 MQTT keys.
4. Copy `strip_max` → V2 LED count.
5. Copy `h_pwr`/`h_bri`/`h_r`/`h_g`/`h_b` → V2 `last_home_state`.
6. Optionally copy `fw_temp`, `dbg_rej88`, `boot_count`.
7. Do **not** erase `storage` on success; keep it until V2 is marked healthy
   so a USB rollback to old FW still finds credentials.
8. Never call `nvs_flash_erase`. Never send `RESET_WIFI` during migration.

Home state writes are debounced 1.5 s (`LAMP_HOME_NVS_DEBOUNCE_US`).

---

## 4. Serial USB protocol and LED pins

| Item | Value | Source |
| --- | --- | --- |
| LED data GPIO | **8** | `LED_STRIP_GPIO_PIN` |
| LED model | WS2812, pixel format **GRB** | `led_init` |
| Drive | SPI2 + DMA (not RMT in the live path) | `led_strip_spi_config_t` |
| Compile-time max LEDs | 2000 | `LED_STRIP_NUM_LEDS` |
| USB | USB-Serial-JTAG (`usb_serial_jtag_driver_install`) | `task_serial` |
| Host baud used by desktop | 115200 | `serial_ambilight_port_discovery.dart` |

Serial framing (`task_serial` comments + parser):

| Bytes | Meaning |
| --- | --- |
| `0xAA` | ping; device replies `0xBB` and briefly lights LED0 green |
| `0xA5 0x5A` + `uint16 LE` | logical LED count; `0` means compile-time max |
| `0xFF` … `0xFE` | legacy frame, tuples `(idx8, r, g, b)` max 256 LEDs |
| `0xFC` … `0xFE` | wide frame, tuples `(idx_lo, idx_hi, r, g, b)` |
| `0xF0` | PC release handoff |
| `0xF1` + mode | temporal mode; ACK `0xF1` + mode |

While serial was active in the last 2.5 s, UDP LED frames are dropped
(`serial_ma_prednost_USB`). Wi-Fi radio is **not** stopped anymore
(`task_monitor` comment).

V2 USB path should keep a compatible handshake (`0xAA`/`0xBB`) so a mixed
fleet can still be found, then speak the V2 framed protocol with `device_id`.

---

## 5. MQTT / HA (legacy topics V2 should keep or bridge)

Device id in topics is the legacy `AFxxxxxx` form.

| Topic | Direction | Payload |
| --- | --- | --- |
| `alfred/discovery` | pub retain | `{"id":"<id>","name":"Lampa <id>"}` |
| `homeassistant/light/<id>/config` | pub retain | HA MQTT discovery JSON |
| `alfred/devices/<id>/#` | sub | commands |
| `alfred/devices/<id>/status` | pub LWT | `{"status":"online"}` / LWT `{"status":"offline"}` |
| `alfred/devices/<id>/power` | sub | `true`/`false`/`1` |
| `alfred/devices/<id>/power/state` | pub retain | `true`/`false` |
| `alfred/devices/<id>/brightness` | sub | 0–100 |
| `alfred/devices/<id>/brightness/state` | pub | decimal |
| `alfred/devices/<id>/color` | sub | RGB |
| `alfred/devices/<id>/color/state` | pub | RGB |
| `alfred/devices/<id>/ota` | sub | firmware URL |

V2 device_id is specified as `al-xxxxxxxx` from eFuse MAC. Migration must
keep a mapping from legacy `AFxxxxxx` so HA entities can be updated rather
than duplicated. Native Matter is out of scope for this phase.

---

## 6. Implications for V2 implementation

- Wireless upgrade path is real: dual OTA slots already on the device.
- Keep partition table identical to legacy for wireless transition.
- Host V2 binary over HTTP on the PC; old FW cannot accept a raw POST upload.
- Enable rollback in V2 **bootloader** config; document that wireless-only
  upgrade keeps the old bootloader until USB.
- Migrate NVS `storage` keys listed above; do not erase NVS.
- Discover old devices by UDP `DISCOVER_ESP32` on 4210, mDNS hostname
  `ambilight-AFxxxxxx.local`, and optional `GET /api/status`.
- LED: GPIO 8, WS2812 GRB, USB-Serial-JTAG.
