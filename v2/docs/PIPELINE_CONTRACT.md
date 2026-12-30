# AmbiLight V2 pipeline contract

Status: **binding** for STEP 1+.  
Date: 2026-12-30.  
Scope: PC capture/audio → Sampling LUT → encoder → USB/Wi-Fi → ESP parser → `active_owner` → render → `led_strip_refresh()`.  
This file is the single source of truth. Firmware, engine, and UI must match it. Diagnostics that show a target rate instead of a measured rate are forbidden.

---

## 1. Live root-cause findings (STEP 0)

Measured on the running stack, read-only:

| Probe | Value |
| --- | --- |
| Engine | `127.0.0.1:17820`, `ui_mode=screen`, `active_owner=manual`, `auto_paused=true` |
| UI rate fields | `hz=40` (governor **target**), `tx_fps=0`, `rx_fps=null` |
| Capture | `dxgi`, `/api/scan-preview` returned 106 colours |
| LUT | 106 LEDs, **every** `rect=null`, `taps=[]` |
| Sampled RGB | every LED `[8,6,4]` on two samples 800 ms apart |
| Layout | `/api/layout` → `layout: null`, one segment, `anchors: []`, `canvas: null` |
| Disk config | `%APPDATA%\AmbiLightV2\config.json` has `"saved_layout": []` |
| Lamp | `al-d4cbada4` @ `192.168.1.124`, **fw `2.0.0`**, `led_count=106`, **`mode=0` (HOME)**, RGB `255,92,72` (= last Light colour), bri 58 |
| Transport | Wi-Fi, `usb_path=null`. USB is not in the live path. |
| Lamp HTTP | `/api/status` has **no** `rx_fps` / `crc_err` (2.2 firmware source would emit them) |
| Overlay | `/api/overlay` → `on=false` during this probe |
| Flash | **not performed** |

### 1.1 Why Chase is smooth and Screen/Music hold a static light

Chase never uses the Sampling LUT. Screen and Music do.

**Chase path (works):**

1. UI `Canvas.tsx` posts `/api/wizard/preview` every 40 ms (`Canvas.tsx:258-286`) with `chase_on`.
2. Tick loop sees `preview.active` and calls `push_preview` (`runtime.rs:500-503`), **not** `push_lights`.
3. `preview_rgb()` paints a moving 9-LED comet from LED index only (`output.rs:334-356`). No capture, no LUT.
4. `dispatch()` sends that RGB to the lamp (`output.rs:420-429`). Lamp enters stream and the comet moves.

**Screen path (static):**

1. Capture itself is alive: `need_capture` is true for `ui_mode=="screen"` (`runtime.rs:428-484`), backend `dxgi`, `last_frames` non-empty (`scan-preview` returned 106 colours).
2. LUT build requires a real strip geometry. `build_sampling_lut_ex` (`mapping.rs:492-591`):
   - if `strip.layout` is `Some`, `fill_layout_rects` writes per-LED rects (`scan.rs:283-357`);
   - else it walks `segments`. Empty `anchors` make `interpolate_segment` return `None` (`mapping.rs:224-226`); `canvas: null` skips the canvas fallback (`mapping.rs:556-586`).
3. Live layout is exactly that empty geometry (`layout: null`, `anchors: []`, `canvas: null`). Disk `saved_layout` is `[]`, so a restart cannot restore corners either (`runtime.rs:150-154`).
4. Result: 106 LUT entries with `rect=null` and empty taps (`mapping.rs:503` default `LedSample`).
5. `sample_lut_cropped` then hits the fallback and writes **`[8,6,4]` for every LED** (`capture.rs:154-174`). Two live samples 800 ms apart were identical `[8,6,4]`. Broken Offset/Depth cannot change Screen colour today because **no rect is ever sampled**.
6. `push_lights` therefore processes a constant vector (`output.rs:241-262`). After the first send, `unchanged` is true and the function **returns without TX** for up to 1000 ms (`output.rs:264-268`). The next send sets `FLAG_STATIC_HOLD` (`output.rs:270`, `stream_flags` at `output.rs:120-123`).
7. Live lamp stayed `mode=0` HOME with Light RGB `255,92,72` across a 2 s poll while the engine reported `ui_mode=screen`. The lamp was **not** showing a live edge sample. HOME + last Light colour is the visible “static light”.

**Music path (static):**

1. `need_capture` is true only for `screen` and `pc` (`runtime.rs:428`). Music does **not** grab frames.
2. There is no audio→LED mapper. WASAPI peak is used only as a detector hint (`activity.rs`, `detector.rs:63-67`). `allow_auto_music` is `false` in live config.
3. Music still calls `push_lights` (`runtime.rs:507-508`) with `ui_mode=="music"`. Sampling uses stale/empty frames or the same empty LUT, then the same `[8,6,4]` / `last_rgb` hold (`output.rs:253-262`).
4. Music flags add `FLAG_FAST | FLAG_RAW_LOW_LATENCY` (`output.rs:125-126`) but the RGB payload does not change, so the lamp holds.

**Why the UI still says `Syncing edges · 40 Hz` and `Auto · Cinema`:**

- Badge uses `status.hz` (`App.tsx:397`, `App.tsx:888-890`).
- `/api/status` sets `hz` from `governor.target_hz()` (`api.rs:82`, `api.rs:103`).
- Full governor target is the constant **40** (`governor.rs:46-48`).
- That number is **not** `tx_fps` and **not** `rx_fps`. Live `tx_fps` was `0`. Live `rx_fps` was `null`.
- Cinema label comes from detector/profile strings (`App.tsx:398-400`, `App.tsx:571-573`). Live probe was actually `activity=Desktop`, `scene=neutral`, `auto_paused=true`. The 40 Hz badge is still the governor target whenever Full mode is active.

**Transport / firmware notes that are real but secondary to the empty LUT:**

- Live lamp reports `fw=2.0.0`. Source firmware is `2.2.0` (`al_config.h:5`). Engine therefore treats the lamp as pre-2.1: `uses_v21_protocol("2.0.0")==false` (`stream.rs:311-316`).
- UDP then sends the compact `AL | seq | count | RGB` frame (`output.rs:198-206`) and **does not call `note_tx`**. That is why live `tx_fps` stayed 0 even if compact packets left the PC.
- Compact frames carry **no flags**, so `STATIC_HOLD` / `DELTA_RLE` / CRC16 are not on the live 2.0.0 path.
- Chase still works on that compact path because the RGB itself changes every preview tick.
- 2.2 source parser, CRC16, DELTA_RLE, HALF_RES apply only after the lamp actually runs ≥2.1 / ≥2.2 (`stream.rs:311-323`, `stream_udp.c:76-86`).
- Live lamp HTTP has no `rx_fps`, matching 2.0.0, not the 2.2 `ws_ctrl.c:59-64` status block.
- Frames contain **no `device_id`**. Routing is `usb_path` first, else UDP to `rec.ip:4048` (`output.rs:420-429`). Live target is Wi-Fi `192.168.1.124`. A second discovered node `AFCDBC88` @ `192.168.1.108` is `v2=false`.
- Packet capture of UDP 4048 was attempted and denied by the OS (`pktmon` access denied). Lamp `mode=0` is the live proof that Screen was not driving the strip.

**Owner notes:**

- Live owner was `manual`, not `wizard`. `stream_allowed()` is false only for Wizard (`owner.rs:40-42`, `runtime.rs:214-216`). Manual does **not** by itself block `push_lights`.
- Chase/preview can keep `preview.active` true; while it is true, Screen/Music never run (`runtime.rs:502-508`).
- `/api/chase` refreshes a wizard lease only if already Wizard (`api.rs:665`, `runtime.rs:245-250`). Wizard preview `on:false` is ignored while owner is Wizard (`api.rs:698-701`).
- `set_mode("screen")` calls `take_manual_control()` first (`api.rs:435-437`, `runtime.rs:218-226`). Screen does **not** currently acquire `LeaseOwner::Stream`.

### 1.2 Why Offset/Depth exceed 100% and the overlay blinks

**Blink (exact):**

1. Every margin edit updates React `scanMargins` (`App.tsx:671-676`, `ScanArea.tsx:47-50`).
2. `useEffect` depends on `scanMargins` and calls `api.overlay(...)` on every change (`App.tsx:373-382`).
3. Engine `apply_overlay` → `apply_now` **destroys every overlay HWND and creates new ones** (`overlay.rs:249-256`, `destroy_all` at `overlay.rs:305-313`).
4. Dragging Offset/Depth therefore recreates the fullscreen overlay many times per second. That is the extreme blink.

**Offset/Depth > 100% (exact causes, stacked):**

1. **px vs % unit bug.** `DirectEdgeCanvas` defaults to `unit="px"` (`DirectEdgeCanvas.tsx:50`). The scrubber is `LightScrubber`, a brightness control whose pointer/wheel path is hard-clamped to **0..100** (`headless.ts:26-39`, `LightScrubber.tsx:28-33`). In px mode the displayed value is already a pixel length (`DirectEdgeCanvas.tsx:148-160`). A 2560-wide monitor at 8% depth is ~205 px, which this control cannot represent. The first drag snaps toward 0..100 **pixels**, then converts back with `(v / dim) * 100`. Units and clamp domain do not match.
2. **Local UI state is not clamped.** Drag writes percent with a 45/40 cap (`DirectEdgeCanvas.tsx:115-124`), but `persistSide` / `ScanArea.persist` store whatever they are given (`DirectEdgeCanvas.tsx:55-61`, `ScanArea.tsx:47-50`). Engine `clamp_margins` runs only on POST (`api.rs:893-894`, `scan.rs:92-111`). `saveScanMargins` returns the clamped object (`api.rs:910`) and the UI **throws that response away**.
3. **Overlay labels print the raw number as percent** with no clamp: ``Offset ${m.offset_pct}% · Depth ${m.depth_pct}%`` (`overlay.tsx:155`). If local state holds a pixel length, the overlay shows that pixel length as `%`.
4. Live engine margins themselves are sane percents (example: DISPLAY1 right `depth_pct=7.537`). `7.537% × 2560 px = 193 px`. The reported **193%** is that pixel length labelled as percent. The same conversion produces values such as 127, 266, 536 when the band is measured in pixels of a 1080 / 1440 / 2560 edge (`overlay.tsx:22-41` already multiplies percent by overlay width/height; a second pixel interpretation explodes the band).
5. Engine LUT clamp (`scan.rs:92-141`, `effective_margins` at `scan.rs:146-156`) cannot save Screen today because the live LUT has **zero rects**. Offset/Depth never reach `band_rect` (`scan.rs:171+`) until layout corners exist.

Sensitivity of `LightScrubber` (`lightScrubDelta`, `headless.ts:20-24`) can move the value quickly, but the 0..100 brightness clamp is the wrong domain; it is not a missing `* sensitivity` on the engine.

---

## 2. Binary stream (V2.1+ / V2.2)

All multi-byte integers are **big-endian**. UDP payload is the raw frame. USB payload is **COBS(frame) + 0x00**.

### 2.1 Header (12 bytes) + payload + CRC16

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 2 | magic `A L` (`0x41 0x4C`) |
| 2 | 1 | version `2` |
| 3 | 1 | flags |
| 4 | 2 | `seq` u16 BE |
| 6 | 2 | `led_count` u16 BE |
| 8 | 2 | `offset` u16 BE (LED index) |
| 10 | 2 | `chunk` u16 BE |
| 12 | N | payload |
| 12+N | 2 | CRC16 u16 BE over bytes `[0 .. 12+N)` |

Source of truth: `stream.rs:3-17`, `encode_frame` `stream.rs:57-69`, `decode_frame` `stream.rs:81-119`, firmware `stream_proto.h:7-18`, `stream_proto.c:22-57`.

Compact pre-2.1 frame (live 2.0.0 path, **legacy only**): `A L | seq_be | count_be | RGB`. No version byte, no flags, no CRC. Engine: `output.rs:198-206`. Firmware fallback: `stream_udp.c:46-56`. This compact frame is **not** a legal V2.2 stream.

### 2.2 CRC16

- Polynomial **0x1021**
- Init **0xFFFF**
- No reflect, no xor-out
- Covers header+payload, not the CRC bytes themselves

`stream.rs:19-32`, `stream_proto.c:7-19`.

### 2.3 Flags

| Flag | Bit | Meaning |
| --- | --- | --- |
| `STATIC_HOLD` | `0x01` | Hold last RGB; skip EMA. Used for Light, unchanged keepalive, blackout. |
| `CALIB_SINGLE` / `CALIBRATION` | `0x02` | Calibration / preview. Firmware may take calib lock. |
| `FAST` | `0x04` | Short EMA tau. |
| `SOFT` | `0x08` | Cinema EMA tau. |
| `RAW_LOW_LATENCY` | `0x10` | Gaming / Music / calib: copy target to display, no EMA. |
| `FULL` | `0x20` | Payload is raw RGB, 3 bytes × chunk LEDs. |
| `DELTA_RLE` | `0x40` | Payload is RLE of wrapping deltas vs previous full frame. |
| `HALF_RES` | `0x80` | Payload is every even LED; odd LEDs are the mean of neighbours. |

`FULL`, `DELTA_RLE`, and `HALF_RES` are mutually exclusive. Encoder clears those three bits before choosing one (`stream.rs:445-469`).

### 2.4 FULL

- Payload length = `chunk * 3`.
- Uncompressed decode requires exact datagram length `12 + chunk*3 + 2` (`stream.rs:96-102`, `stream_proto.c:32-36`).
- Keyframe at least every `KEYFRAME_MS = 400` (`stream.rs:8`).
- Gaming (`RAW_LOW_LATENCY`) and calibration (`CALIB_SINGLE`) stay FULL (`stream.rs:443-454`).

### 2.5 DELTA_RLE

1. `delta[i] = curr[i] wrapping_sub prev[i]` (`stream.rs:362-366`).
2. RLE pairs `(count: u8, value: u8)`, `count` in 1..255 (`stream.rs:325-338`).
3. Decoder expands RLE to `led_count*3` bytes, then `out[i] = prev[i] wrapping_add delta[i]` (`stream_proto.c:64-80`, `stream.rs:417-421`).
4. Chosen only when not a keyframe, prev length matches, and RLE delta is smaller than raw (`stream.rs:456-468`).

### 2.6 HALF_RES

1. Encoder emits RGB of LEDs `0,2,4,...` (`stream.rs:377-384`).
2. Decoder: even LED = sample `led/2`; odd LED = mean of neighbouring samples (`stream.rs:387-405`, `stream_proto.c:82-102`).
3. Allowed when the encoder is told `allow_half_res`. USB currently allows it only when not RAW and not CALIB (`output.rs:86-89`). Contract: HALF_RES is legal on USB **and** Wi-Fi when the datagram stays ≤ 1200 bytes and the frame is not gaming/calib/keyframe.

### 2.7 STATIC_HOLD

- Engine sets it for `ui_mode=="light"` or unchanged keepalive (`output.rs:120-123`, `output.rs:270`).
- Firmware copies `s_target` to `s_display` with no EMA (`light_model.c:211-212`, `light_model.c:530`).
- A hold of a **constant** sampled colour is legal. A hold caused by an empty LUT is a pipeline fault, not a valid Screen frame.

### 2.8 RAW_LOW_LATENCY

- Music and Gaming (`output.rs:125-126`).
- Firmware skips EMA (`light_model.c:211-212`).
- Does not excuse a missing audio mapper or a frozen RGB vector.

### 2.9 CALIB_SINGLE

- Bit `0x02`. Chase/preview/calib use `calib_stream_flags` (`calibration.rs:19-24`).
- Firmware: calib frame sets calib lock; non-calib stream is ignored while `s_override || s_calib` (`light_model.c:484-492`).
- Preview must be cleared and calib lock released before Screen/Music may own the strip.

### 2.10 Sequence, fragment, ports

- `seq` increments per frame; newer if `(seq-last) < 0x8000` (`stream_proto.c:115-119`). `seq==0` is accepted as legacy (`light_model.c:336-338`).
- Max UDP datagram **1200** bytes (`stream.rs:7`). Larger FULL frames fragment on `offset`/`chunk`.
- Wi-Fi stream port **4048** (`al_config.h:11`). Legacy ambilight port **4210**. Beacon **4212**.
- Stream timeout **2500 ms** then HOME (`al_config.h:15`, `light_model.c:231-241`).
- USB recent window blocks UDP (`stream_udp.c:118`, `usb_link.c:23-25`). Live lamp had no USB path.

### 2.11 Render

- Parse → `al_light_submit_stream` (`light_model.c:475-539`) → `s_target` → render task (`light_model.c:248-253`) → `push_display_unlocked` → **`led_strip_refresh()`** (`light_model.c:87-106`).
- Render period 16 ms for ≤300 LEDs (`light_model.c:60-62`). Live count is 106.

---

## 3. `active_owner` rules

Priority, high wins (`owner.rs:4-12`):

```
wizard  >  manual  >  stream  >  auto  >  ha
```

Numeric order in code today is `Ha=1, Auto=2, Stream=3, Manual=4, Wizard=5` (`owner.rs:6-11`). That order is binding.

| Owner | May drive LEDs | Stream allowed | Auto detector |
| --- | --- | --- | --- |
| wizard | preview / calib / chase only | **no** | no |
| manual | Light colour, explicit user lock | yes | no |
| stream | Screen or Music frames | yes | no |
| auto | Screen/Music from detector | yes | yes |
| ha | Home Assistant | no exclusive stream | yes if not overridden |

`stream_allowed` is false only for Wizard (`owner.rs:40-42`).

### 3.1 How Screen/Music take the strip after Light or Chase

Required hand-off, in order:

1. Stop Chase/preview: `preview.active=false`. Wizard `on:false` must actually clear preview; the current “held while Wizard” branch (`api.rs:698-701`) is illegal for this hand-off.
2. If owner is Wizard, `end_wizard` → Manual (`runtime.rs:261-269`), firmware calib lock off (`runtime.rs:272+`, `calibration_exit`).
3. Set `ui_mode` to `screen` or `music`.
4. Acquire **`stream`** if the user picked Screen/Music explicitly, or **`auto`** if Auto is on. Do **not** leave the lease on Manual after the user asked for Screen/Music (`api.rs:435-455` currently calls `take_manual_control()` first).
5. Light mode must stop sending `STATIC_HOLD` solids (`output.rs:284-285`).
6. Screen starts capture + LUT sample + encode + TX to the selected `device_id`.
7. Music starts the audio mapper (not implemented today) and TX. Music must not reuse a frozen Screen LUT sample as “music reactive”.
8. First accepted stream frame puts firmware in `AL_MODE_STREAM` (`light_model.c:527-528`). HOME (`mode=0`) while UI says Screen is a fault.

Wizard timeout 15 min (`owner.rs:49`). Lower owner cannot steal a live higher lease (`owner.rs:98-102`).

---

## 4. Unified scan ranges

All engines, overlays, and UI controls use **percent of that monitor edge**, never raw pixels in `offset_pct` / `depth_pct`.

| Field | Range |
| --- | --- |
| brightness | `0..100` % |
| `offset_pct` | `0.0 .. 45.0` |
| `depth_pct` | `1.0 .. 40.0` |
| one side `offset+depth` | `<= 50.0` |
| opposite pair `offset_a+depth_a+offset_b+depth_b` | `<= 100.0` |

Clamp on every write, including UI local state, overlay labels, and engine POST (`scan.rs:92-141`). Overlay and scrubber must show the clamped percent. Pixel display is allowed only as a converted view: `px = pct/100 * edge_px`, and the stored value remains percent.

Cinema letterbox may raise live LUT offset via `max(user, letterbox)` without writing the user value back (`scan.rs:144-156`). Letterbox itself is percent of the frame (`runtime.rs:324-338`).

Broken Offset/Depth **must not** be able to empty the LUT. Live Screen is empty because layout is missing, not because margins are currently >100%. After layout exists, `fill_layout_rects` + `band_rect` must still emit a 1 px minimum band (`scan.rs:349-353`).

---

## 5. PC mode removal

`pc` is not a legal `ui_mode`. Remove it from:

- UI mode union and badges (`App.tsx:45`, `App.tsx:222`, `App.tsx:893-894`)
- engine `set_mode("pc")` (`api.rs:446-447`)
- capture/send predicates that treat `pc` as Screen (`runtime.rs:357`, `runtime.rs:380`, `runtime.rs:423-428`)
- config `startup_mode: "pc"` (live config line 5)

Desktop activity may still exist as a Screen **profile**, never as a separate output mode.

---

## 6. Live diagnostics JSON / IPC

`GET /api/status` (and the same object on the UI IPC poll) **must** include measured values:

```json
{
  "capture_fps": 0,
  "tx_fps": 0,
  "rx_fps": 0,
  "accepted_frames": 0,
  "dropped_seq": 0,
  "crc_err": 0,
  "last_drop_reason": "",
  "active_owner": "stream",
  "active_transport": "wifi",
  "target_device_id": "al-d4cbada4",
  "lut_rect_count": 0,
  "frame_bytes_avg": 0,
  "last_rgb_sample": [0, 0, 0]
}
```

Rules:

- `capture_fps`, `tx_fps`, `rx_fps` are counted over a 1 s window from real events.
- `lut_rect_count` is the number of LUT LEDs whose `rect` is non-null. Live STEP 0 value is **0**.
- `last_rgb_sample` is one real sampled LED, not `[8,6,4]` fallback unless that fallback is explicitly flagged.
- `target_device_id` is the lamp that receives the frame. Frames themselves carry no id; this field is the engine routing decision.
- `active_transport` is `usb` or `wifi`.
- `last_drop_reason` is one of: `none`, `unchanged_hold`, `empty_lut`, `preview_active`, `wizard_block`, `crc`, `seq`, `usb_busy`, `no_target`, `decode`.
- Firmware ≥2.2 already exposes `rx_fps`, `dropped_seq`, `crc_err` (`ws_ctrl.c:59-64`). Engine must copy them; live 2.0.0 lamp cannot, so `rx_fps` stays unknown until the lamp runs 2.2.

### FORBIDDEN

Displaying hardcoded or target **40 Hz** (or any governor/`profile.target_hz` value) as if it were the live refresh rate.

The Screen/Music badge must show measured `tx_fps` and `rx_fps`.  
`status.hz` from `governor.target_hz()` (`api.rs:82`, `governor.rs:46-48`, `App.tsx:397`, `App.tsx:888-890`) is a **cap**, not a diagnostic.

---

## 7. Binding pipeline (one frame)

1. **Capture / audio.** Screen: DXGI/GDI frame into `last_frames`. Music: PCM/features, not a frozen desktop sample. (`runtime.rs:428-484`; Music capture is currently absent.)
2. **LUT.** `rebuild_lut` → `build_sampling_lut_ex` (`runtime.rs:318-341`). Requires saved corners. `lut_rect_count` must equal mapped LED count (minus intentional gaps).
3. **Sample.** `sample_lut_cropped` (`output.rs:241-243`, `capture.rs:147-176`). Fallback `[8,6,4]` is a fault if the layout is supposed to be valid.
4. **Encode.** V2.2: `encode_transport` FULL / DELTA_RLE / HALF_RES + CRC16 (`output.rs:68-105`, `stream.rs:434-476`). USB: COBS (`usb.rs:47-56`). Wi-Fi: raw datagram to `ip:4048`.
5. **Target.** Selected `device_id` → `usb_path` or `ip`. Record `target_device_id` and `active_transport`.
6. **ESP parse.** COBS if USB (`usb_link.c:114-126`); UDP `dispatch` (`stream_udp.c:76-86`); `al_proto_decode`; expand; `al_light_submit_stream`.
7. **Owner.** Wizard/preview wins. Otherwise stream frames accepted only when calib/override lock is clear.
8. **Render.** `render_once` → `led_strip_refresh` (`light_model.c:87-106`, `light_model.c:248-253`).
9. **Diagnostics.** Increment capture/tx/rx; never substitute 40.

Chase remains a preview path and must not be used as proof that Screen sampling works.

---

## 8. STEP 1 repair order (non-binding schedule, binding outcomes)

1. Persist and load a real `StripLayout` with corners; refuse Screen TX if `lut_rect_count==0`, and surface `last_drop_reason=empty_lut`.
2. Implement Music audio→LED; stop treating Music as a silent Screen sample.
3. Hand off owner Light/Chase → Screen/Music as in §3.1; clear preview.
4. Speak V2.2 to a 2.2 lamp; stop using compact frames once `fw>=2.1`. Live lamp is still `2.0.0`.
5. Clamp Offset/Depth in UI + overlay; store percent only; stop overlay HWND recreate on every pointer move (update in place).
6. Replace the 40 Hz badge with measured `tx_fps`/`rx_fps`.
7. Remove `pc` mode.

STEP 0 did not change firmware, engine, or UI. Lamp was not flashed. NVS was not erased.
