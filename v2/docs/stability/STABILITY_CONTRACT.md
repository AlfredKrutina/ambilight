# AmbiLight V2 stability contract

Status: **frozen** for branch `fix/stability-core`.  
Date: 2026-12-30.  
Scope: `v2/` only (engine, firmware, Tauri UI).  
This file is the source of truth for Phases 1–7. Do not change wire protocol or shared timeouts without updating this contract first.

Existing live pipeline notes remain in `v2/docs/PIPELINE_CONTRACT.md`. Where the two disagree, **this file wins** for stability work.

---

## 0. Product invariants

- Default user path: **Screen / Ambilight**. User sets it once; the app recovers silently.
- Main output states: `OFF`, `SCREEN`, `STATIC` (`ui_mode=light`). `music` and Auto stay optional and activate only by explicit user action.
- Config key is **`auto_switch`** (not `auto_switch_enabled`). Hard default: **`false`**.
- If `auto_switch == false`, detector / fullscreen / audio / game must not change profile, ownership, or hysteresis.
- No spontaneous Neutral ↔ Gaming ↔ Cinema switching on the default path.
- Letterbox is an optional Screen switch, default **`false`**. It must never change the whole mode from YouTube audio.
- Silent recovery: Alt-Tab, resolution, HDR/SDR, DXGI loss, short Wi-Fi drop, DHCP IP change, USB unplug/replug, sleep/wake, monitor hotplug, stuck overlay, missing HTTP. No popups, no black flash, no HOME color jump, no mode flip.

---

## 1. Frozen constants

### 1.1 Timing

| Name | Frozen value | Current code |
|---|---|---|
| Screen Hz USB | 50–60 | profile/governor only; no USB/Wi-Fi split (`detector.rs:36-40`, `runtime.rs:536-545`) |
| Screen Hz Wi-Fi | 30–40 | same |
| Screen EMA | 50 ms | Neutral 55 / Cinema 130 / Gaming 0 (`detector.rs:43-49`) |
| Dark-scene deadzone | ±2 RGB | missing |
| Output keepalive on static scene | **150 ms** | last TX tracked separately from EMA tick (`output.rs`) |
| Firmware hold last color | **150–5000 ms** no HOME fade | hold to `AL_STREAM_HOLD_MS` 5000, then fade (`al_config.h`, `light_model.c`) |
| Firmware stream end | **8000 ms** slow fade to dark | **2500 ms** restore HOME (`al_config.h:15`, `light_model.c:215-226`) |
| Explicit `off` | immediate black | already (`light_model.c:372-388`) |
| USB-live UDP drop window | **1000 ms** | `al_usb_recent()` exists, unused; window currently 2500 ms (`usb_link.c:23-25`) |
| DXGI ACCESS_LOST backoff | 100 → 250 → 500 → 1000 ms, cap 1000 | immediate reopen, fallback after 8 fails (`capture.rs:156-231`) |
| Late WGC/GDI fallback | after **4000 ms** continuous DXGI fail | after 8 fails (`capture.rs:224`) |
| Return to DXGI | silent retry after fallback | partial |
| Blackout | stable lock/sleep/monitor-off **> 400 ms** | already (`runtime.rs:467-476`) |
| Wizard firmware lease | **9000 ms** | **500 ms** (`al_config.h:16`) |
| Wizard UI/engine refresh | **2000 ms** | UI **4000 ms** (`SetupWizard.tsx:79-81`); engine TTL **15 min** (`owner.rs:49`) |
| Engine wizard TTL | **9000 ms** | 15 min |
| UI status poll, window visible | **500 ms** | **125 ms** (`App.tsx:54`) |
| UI status poll, tray/hidden | **2000 ms** or stop | window destroy stops poll (`lib.rs:244-250`) |
| Log rotation | 4 MB, keep 3 files | append only (`main.rs:25-37`) |

### 1.2 Transport / protocol

| Name | Frozen value | Notes |
|---|---|---|
| Live stream encoding for fw ≥ 2.1 | **FULL frame** (`stream_encoding=compat` or equivalent force) | current default `auto` = delta+RLE (`config.rs:69-71,113-114`) |
| fw 2.0.x | keep compact `AL\|seq\|count\|RGB` | live lamp reported `2.0.0`; source is `2.2.0` |
| UDP stream | 4048 | `al_config.h:11` |
| V2 beacon | 4212 `ALV2\|…` | `al_config.h:10` |
| Legacy discover | 4210 `ESP32_PONG` | V2 firmware does **not** listen/reply on 4210 |
| Max UDP datagram | 1200 | `al_config.h:17` |
| USB framing | COBS + `0x00` | `usb_link.c` |
| Engine USB vs UDP | USB first; UDP only if USB send fails | already (`output.rs:554-564`) |
| Firmware USB vs UDP | if valid USB stream packet in last 1000 ms, drop UDP 4048 | **not implemented** (`stream_udp.c:89-103`) |
| Discovery merge | canonical `al-…`, then legacy `AF…`, then IP with DHCP remap | PONG currently forces `v2=false` (`protocol.rs:65-66`) |
| Engine API | `127.0.0.1:17820` | `main.rs:60-63` |
| Singleton | `Local\AmbiLightV2Engine` | `singleton.rs:19` |

### 1.3 Config schema (target)

Path: `%APPDATA%\AmbiLightV2\config.json` (`config.rs:167-179`).

| Key | Frozen default | Current |
|---|---|---|
| `startup_mode` | `"screen"` | already |
| `auto_switch` | `false` | `true` (`config.rs:48-49,152`) |
| `saved_brightness` | last user value, fallback `40` | missing; runtime hardcodes 40 (`runtime.rs:139`) |
| `music_energy` | `70` | engine 70, UI start 50 (`App.tsx:103`) |
| `stream_encoding` | `"compat"` for live FULL | `"auto"` |
| `letterbox` | `false` | no UI; cinema crop only |
| `start_with_windows` | keep key; implement HKCU Run **or hide** | stored, unused |
| `start_minimized` | keep key; honor at Tauri start **or hide** | stored, unused |
| `wake` | honor or hide | stored, unused (`runtime.rs:479-486`) |
| `capture` | honor or hide | stored, unused |
| `saved_power` | persist | already |
| `saved_layout` | never wipe user layout; if empty, silent primary-monitor ring | empty layout → `[8,6,4]` fallback |

Log path frozen: `%APPDATA%\AmbiLightV2\engine.log` (today logs go to `%APPDATA%\AmbiLight\engine.log`, `config.rs:181-197`).

### 1.4 Firmware ESP32-C3

| Item | Frozen | Current |
|---|---|---|
| Version string | keep `AL_FW_VERSION`; align CMake `PROJECT_VER` | `"2.2.0"` vs CMake `"2.1.0"` |
| `WIFI_PS_NONE` | required | **already done** (`wifi_mgr.c:65,123`) |
| SPI DMA + ISR IRAM | required | **already done** |
| USB-JTAG text logs during binary stream | disable / redirect | `ESP_LOGI` shares USB-Serial/JTAG |
| NVS in render/stream loop | forbidden | render loop clean; wifi/mqtt commit immediately |
| Task prio | render/USB/UDP highest; HTTP lower + short timeouts | render 8, USB 7, UDP 6 |
| USB-only lamp without IP/HTTP counters | not an error | engine skips HTTP stats (`lamp.rs:110-111`) |

---

## 2. API endpoints (engine)

Bind `127.0.0.1:17820`. Router `api.rs:20-66`.

Existing: `/api/health`, `/api/status`, `/api/devices`, `/api/devices/scan`, `/api/devices/add`, `/api/monitors`, `/api/power`, `/api/brightness`, `/api/legacy/ota-plan`, `/api/legacy/ota-info`, `/api/legacy/ota`, `/api/legacy/ota-status`, `/api/ha`, `/api/ha/config`, `/api/ha/test`, `/api/config`, `/api/override`, `/api/wizard`, `/api/mode`, `/api/scene`, `/api/music-energy`, `/api/music-profile`, `/api/light-profile`, `/api/color`, `/api/select`, `/api/performance`, `/api/reconnect`, `/api/layout`, `/api/chase`, `/api/wizard/preview`, `/api/devices/led-count`, `/api/devices/setup`, `/api/devices/rename`, `/api/devices/identify`, `/api/devices/calibrate`, `/api/devices/remove`, `/api/scan-margins`, `/api/scan-margins/reset`, `/api/scan-preview`, `/api/scan-lut`, `/api/capture/pause`, `/api/overlay`.

**UI calls missing endpoint:** `POST /api/stream-mode` (`api.ts:170-171`). Phase 4 must either add it or remove the control. Until then it is a dead switch.

Wizard preview (`POST /api/wizard/preview`) may run only on explicit user test action. Opening the Pásky tab must not start it (`App.tsx:877`).

---

## 3. File ownership (no overlapping edits)

| Phase | Owner files |
|---|---|
| 1 engine config/modes/discovery/logs | `config.rs`, `runtime.rs` (mode/auto/brightness/log only), `detector.rs`, `profile.rs`, `protocol.rs`, `discovery.rs`, `main.rs` (log path/rotation), related tests |
| 1 wizard / Pásky / USB-only | `owner.rs`, `api.rs` (wizard/preview/status), `App.tsx` (wizard auto-open + Pásky live flag only), `Canvas.tsx` (preview gate), `lamp.rs` |
| 2 firmware | `v2/firmware/main/*`, `al_config.h`, `sdkconfig.defaults` |
| 2 engine transport | `output.rs`, `usb.rs`, `stream.rs`, `device.rs`, `lamp.rs` |
| 3 capture/output split | `runtime.rs`, `capture.rs`, `output.rs`, `power.rs`, `overlay.rs`, `mapping.rs`, `wgc_impl.rs` |
| 4 UI | `v2/app/src/*`, `v2/app/src-tauri/src/lib.rs` |

Never edit engine and firmware wire protocol in the same step until this contract is frozen. It is now frozen.

Do not touch `ambilight_desktop/` or `led_strip_monitor_pokus - Copy/`. Those are unrelated dirty trees.

---

## 4. Chapter 3 map (audit → file:line)

### A. Modes

| Invariant | Status | Evidence |
|---|---|---|
| `auto_switch` default false | GAP | `config.rs:48-49,152`; UI `App.tsx:1229` |
| Detector idle when false | PARTIAL | bootstrap `set_manual(Desktop)` `runtime.rs:200-201`; `sample_activity` still runs `runtime.rs:464`; detector `update` gated by `auto_allowed` `runtime.rs:497-498` |
| Default SCREEN | OK | `config.rs:79-80`; `runtime.rs:142-144` |
| One Screen profile, USB/Wi-Fi Hz, EMA, deadzone | GAP | Hz from scene/governor; no deadzone |
| Letterbox optional, default false | GAP | detection always; crop cinema only `runtime.rs:582-597` |
| Main states OFF/SCREEN/STATIC | PARTIAL | UI also exposes Music as third main mode `App.tsx:1139-1146` |

### B. Capture

| Invariant | Status | Evidence |
|---|---|---|
| Capture thread ≠ output thread | GAP | single `tick_loop` `runtime.rs:447-683` |
| Keepalive << firmware fade | GAP | 1000 vs 700 |
| WAIT_TIMEOUT holds frame | OK | `capture.rs:150-154,565` |
| ACCESS_LOST hold + backoff, no black | PARTIAL | hold last frame, fallback after 8 fails `capture.rs:222-231` |
| WGC yellow border refused | OK | `wgc_impl.rs:163-221` |
| Blackout only lock/sleep/off >400 ms | OK | `runtime.rs:467-476` |
| HDR / format change | GAP | staging always BGRA8 `capture.rs:588-596` |
| Monitor hotplug + layout fallback | PARTIAL | `runtime.rs:527-529`; empty layout → `[8,6,4]` |
| CPU Map + median | CURRENT | `capture.rs:618-678`; GPU downscale not present |
| Overlay exclude + cleanup | PARTIAL | `WDA_EXCLUDEFROMCAPTURE` `overlay.rs:464-470`; engine exit does not call `shutdown_overlay` |

### C. Transport / firmware

| Invariant | Status | Evidence |
|---|---|---|
| FULL frame live | GAP | `stream_encoding=auto` delta |
| USB priority engine | OK | `output.rs:554-564` |
| USB priority firmware | GAP | `al_usb_recent` unused; `stream_udp.c` accepts UDP always |
| No HOME jump on short gap | GAP | fade 701–2500, HOME at 2500 `light_model.c:215-246` |
| WIFI_PS_NONE / SPI IRAM | OK | already |
| USB logs vs binary | GAP | console USB-JTAG |
| Discovery V2 vs PONG | GAP | `protocol.rs:65-66`; V2 uses 4212 |
| Wizard TTL vs refresh | GAP | FW 500 ms, UI 4 s, engine 15 min |
| Wizard auto-open only if unset LED count | PARTIAL | `App.tsx:443-451` opens when count unset; HTTP miss can look unset |
| Pásky must not kill stream | GAP | `App.tsx:877` |

### D. Config / UI

| Invariant | Status | Evidence |
|---|---|---|
| Brightness persist | GAP | `runtime.rs:139` |
| Energy default unify | GAP | UI 50 vs engine 70 |
| Log path + rotation | GAP | `AmbiLight` vs `AmbiLightV2`; no rotation |
| Dead switches | GAP | stream-mode, start win/min, wake, capture, LED dots |
| Polling 500 / 2000 | GAP | 125 ms |
| Tray 1:1 | GAP | Auto sends Screen `lib.rs:211` |
| Calm UI errors | PARTIAL | Offline pill only; no Alt-Tab panic |
| Singleton + overlay cleanup | PARTIAL | mutex OK; overlay exit incomplete |

Already resolved / not present: `WIFI_PS_NONE`, SPI DMA IRAM, DXGI WAIT_TIMEOUT hold, 400 ms blackout debounce, engine USB-before-UDP, WGC yellow-border refuse, V2 beacon on 4212.

---

## 5. Implementation decisions (smallest stable choice)

1. Keep real config key `auto_switch`. Do not rename to `auto_switch_enabled`.
2. Letterbox default `false`.
3. Firmware post-timeout fade goes to **dark**, not HOME color.
4. Live TX for fw ≥ 2.1 is FULL frame. Keep compact TX/RX for fw 2.0.x.
5. Dead UI switches: hide from the main path in Phase 4 unless a complete OS/engine path is cheap. Prefer hide over half-implemented autostart.
6. GPU downscale only if it preserves offset/depth LUT geometry; otherwise keep CPU sampling and still split threads.
7. Do not flash firmware unless the user explicitly asks.
