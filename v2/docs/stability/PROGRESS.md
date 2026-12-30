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
| 0 Audit + contract | DONE | read-only audits + this folder |
| 1 Config / auto / wizard | NOT STARTED | |
| 2 Transport / firmware | NOT STARTED | |
| 3 Capture / Alt-Tab | NOT STARTED | |
| 4 Tauri UI | NOT STARTED | |
| 5 Adversarial review | NOT STARTED | |
| 6 Tests + QA checklist | NOT STARTED | |
| 7 Handoff | NOT STARTED | |

## Phase 0 completed steps

- Git status checked; unrelated dirt preserved.
- Branch `fix/stability-core` created from `main`.
- Read-only audits: firmware, engine, Tauri UI.
- Key claims re-checked in source (`config.rs`, `runtime.rs`, `output.rs`, `light_model.c`, `al_config.h`, `protocol.rs`, `stream_udp.c`, `App.tsx`, `lib.rs`, `capture.rs`).
- `STABILITY_CONTRACT.md` frozen.
- Chapter 3 mapped to real files/lines in the contract.

## Open risks

1. Live lamp previously reported fw `2.0.0` while source is `2.2.0`. Compact path must stay until the lamp is actually on ≥ 2.1.
2. Empty `saved_layout` can freeze Screen on fallback `[8,6,4]` (`PIPELINE_CONTRACT.md`).
3. Firmware build not yet executed in this environment (`idf.py` not on PATH).
4. Hardware QA (Alt-Tab, USB unplug, sleep) cannot be proven here.
5. Capture/output split and firmware timeout change must land together with the keepalive numbers in the contract.

## Build / test results

Phase 0: no builds run (audit only).
