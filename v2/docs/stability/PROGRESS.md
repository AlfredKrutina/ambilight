# Stability progress

Branch: `fix/stability-core`  
Start commit of repo HEAD at branch create: `6f1118dd` (`main`)  
Date: 2026-12-30

Unrelated dirty trees left untouched: `ambilight_desktop/`, `led_strip_monitor_pokus - Copy/`.  
`v2/` was untracked at Phase 0 start.

## Toolchains (this PC)

| Tool | Result |
|---|---|
| git 2.55.0 | OK |
| cargo / rustc 1.100.0 | OK |
| node 24.19.0 / npm 12.0.2 | OK |
| Python 3.12.10 | OK |
| cmake / msbuild in PATH | missing |
| idf.py in PATH | missing |
| ESP-IDF | `IDF_PATH=C:\Users\alfid\esp\esp-idf` present; build needs export script |
| pio | missing |
| Firmware flash | not run |

## Phases

| Phase | Status | Notes |
|---|---|---|
| 0 Audit + contract | DONE | commit `d4273c83` |
| 1 Config / auto / wizard | DONE | engine tests PASS; `npm run typecheck` PASS |
| 2 Transport / firmware | DONE | engine tests PASS; firmware `idf.py build` PASS; not flashed |
| 3 Capture / Alt-Tab | DONE | engine/desktop tests PASS; GPU downscale skipped to keep LUT geometry |
| 4 Tauri UI | DONE | typecheck PASS; Tauri `cargo check` PASS |
| 5 Adversarial review | DONE | CRITICAL/HIGH fixed; engine tests + typecheck PASS |
| 6 Tests + QA checklist | DONE | core_tests 35 PASS; `QA_CHECKLIST.md` written |
| 7 Handoff | DONE | firmware built, not flashed |

## Phase 0 completed steps

- Git status checked; unrelated dirt preserved.
- Branch `fix/stability-core` created from `main`.
- Read-only audits: firmware, engine, Tauri UI.
- Key claims re-checked in source.
- `STABILITY_CONTRACT.md` frozen.

## Phase 1 completed steps

- `auto_switch` default `false` in engine config and UI.
- Detector / scene switching skipped when `auto_switch` is false; Screen uses Neutral + EMA 50 ms + dark deadzone ±2.
- Letterbox default `false`; crop runs only when `letterbox` is true.
- Brightness persisted as `saved_brightness`.
- UI music energy start aligned to 70.
- Log path unified to `%APPDATA%\AmbiLightV2\engine.log` with 4 MB / 3-file rotation.
- `ESP32_PONG` with fw `2.x` classified as V2.
- Engine wizard TTL 9000 ms; UI refresh 2000 ms.
- Wizard auto-open skipped for USB-only lamps and pending LED counts.
- Pásky tab no longer starts live preview just because `variant === "strips"`.

## Phase 2 completed steps

- Live TX forced to FULL frames for fw ≥ 2.1; compact path remains for 2.0.x via protocol version check.
- Firmware drops UDP 4048 while USB stream was seen in the last 1000 ms.
- Stream hold 1500 ms, fade to dark, timeout 8000 ms. No HOME jump on short gaps.
- Wizard firmware lease 9000 ms.
- USB-Serial/JTAG console disabled so text logs do not share the binary stream port.
- HTTP recv/send wait timeout 2 s.
- USB-only status falls back to USB hello JSON.

## Phase 3 completed steps

- Capture runs in its own loop; output tick keeps sending even if DXGI stalls.
- Static keepalive is 150 ms.
- ACCESS_LOST holds the last good frame, retries with 100/250/500/1000 ms backoff, and falls back only after 4 s.
- Non-BGRA DXGI formats drop the session instead of copying blindly.
- Overlay turns itself off if `WDA_EXCLUDEFROMCAPTURE` fails; engine shuts overlay down on Ctrl+C.
- GPU downscale was not rewritten: current D3D11 path maps full BGRA and the LUT depends on offset/depth geometry.

## Phase 5–6 completed steps

- Preview now requires wizard ownership or explicit chase, so a late wizard request cannot steal Screen.
- DXGI ACCESS_LOST no longer reopens immediately; backoff is 100/250/500/1000 ms.
- USB scan skips a COM port already held by the live stream.
- Output loop no longer sends USB hello/status on the live COM port.
- Turning `auto_switch` off resets leftover Gaming/Cinema scene to Neutral.
- Firmware UDP drain still discards packets while USB is recent.

## Open risks

1. Existing `%APPDATA%\AmbiLightV2\config.json` that already stores `"auto_switch": true` keeps Auto until the user turns it off.
2. Live lamp previously reported fw `2.0.0` while source is `2.2.0`. Compact path stays until the lamp is flashed to ≥ 2.1.
3. Firmware is built but not flashed.
4. GPU downscale was not rewritten.
5. Screen Hz is still profile/governor based; USB 50–60 / Wi-Fi 30–40 split is not implemented.
6. Hardware QA cannot be proven here.

## Build / test results

Phase 0: no builds run (audit only).

Phase 1:
- Command: `cargo test --manifest-path v2/engine/Cargo.toml -p ambilight-core -p ambilight-engine --offline`
- Result: PASS. ambilight-core lib 16/16, core_tests 33/33, ambilight-engine 6/6.
- Command: `npm run typecheck` in `v2/app`
- Result: PASS (`tsc --noEmit`, exit 0).

Phase 2–6:
- Engine tests after review fixes: PASS (16 + 35 + 7 + 6).
- `npm run typecheck`: PASS.
- Firmware `idf.py build`: PASS. Not flashed.
