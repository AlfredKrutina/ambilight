# AmbiLight V2 on macOS

This tree contains real macOS adapters behind `cfg(target_os = "macos")`. A native Mac build was **not** compiled on the Windows machine that wrote this file. A Mac agent should pull the repo and finish any SDK-name mismatches locally.

## 1. Toolchain

```bash
xcode-select --install
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
source "$HOME/.cargo/env"
brew install node cmake
```

## 2. Permissions

**System Settings → Privacy & Security**:

- **Screen Recording** — required for `CGDisplay::image()` and for `CGWindowListCopyWindowInfo` fullscreen detection.
- **Accessibility** — not required for the current fullscreen probe (window bounds only). Enable it if a later change reads window titles.
- **Input Monitoring** — not required; the overlay is click-through.

After granting Screen Recording, quit and relaunch AmbiLight.

Automation permission may appear if MediaRemote is unavailable and a future fallback is added. Current now-playing uses MediaRemote only.

## 3. Build

```bash
cd v2/engine
cargo test --workspace
cargo build --release

cd ../app
npm install
npm run typecheck
npm run build
npx tauri build
```

Artifacts:

- `v2/engine/target/release/ambilight-engine`
- `v2/app/src-tauri/target/release/bundle/macos/AmbiLight.app`

Copy `ambilight-engine` into `AmbiLight.app/Contents/MacOS/` if the bundler did not.

```bash
cd v2/engine && cargo run --release
cd v2/app && npm run tauri dev
```

Engine: `http://127.0.0.1:17820`. Config: `~/.ambilight-v2/` (`config.json`, `engine.lock`, `ha.token`). Logs: `~/.ambilight/engine.log`.

## 4. Implemented Mac equivalents

| Windows | macOS code |
| --- | --- |
| DXGI capture | `CGDisplay::image()` in `capture.rs` |
| Monitor enum | `CGDisplay::active_displays` |
| WASAPI peak | CoreAudio process tap `CATapDescription` + `AudioHardwareCreateProcessTap` + IOProc peak. If the tap fails, default-output `DeviceIsRunningSomewhere` + volume scalar |
| SMTC now playing | `MediaRemote.framework` `MRMediaRemoteGetNowPlayingApplicationIsPlaying` and `MRMediaRemoteGetNowPlayingInfo` |
| WTS lock | `CGSessionCopyCurrentDictionary` / `CGSSessionScreenIsLocked` |
| Display off | `CGDisplayIsAsleep` |
| Sleep / wake | IOKit `IORegisterForSystemPower` on a CFRunLoop thread |
| Fullscreen / busy | front layer-0 window bounds vs main display |
| `WDA_EXCLUDEFROMCAPTURE` | `NSWindow` `setSharingType: NSWindowSharingNone` (0), plus click-through |
| Named mutex | `flock` on `~/.ambilight-v2/engine.lock` |
| Credential Manager | `~/.ambilight-v2/ha.token` |
| Tray / single instance | Tauri tray + `tauri-plugin-single-instance` |

## 5. What a Mac agent must still verify locally

These are written, but this Windows host cannot compile or run them:

1. `cargo check` / `cargo build` on macOS. If `CATapDescription` selectors or MediaRemote symbols differ on the installed SDK, fix names in `v2/engine/crates/ambilight-desktop/src/mac.rs`. Do not change Windows DXGI/WASAPI paths.
2. Process-tap IOProc: confirm the tap object ID is a startable AudioDevice. If `AudioDeviceStart(tap_id)` fails, create an aggregate device that includes the tap UUID, then start that device. Document the exact failure.
3. Screen Recording prompt on first capture.
4. Overlay: confirm `sharingType == 0` and that a screenshot does not contain the scan lines.
5. Lock the Mac and confirm LEDs black out; wake and confirm capture resumes.

## 6. Bring-up checklist

1. Install CLT, Rust, Node.
2. `cargo test --workspace` in `v2/engine`.
3. `npm run tauri build` in `v2/app`.
4. Grant Screen Recording.
5. Confirm two displays keep independent scan margins.
6. Toggle **Show scan overlay**, confirm click-through, Esc destroys overlay windows.
7. Play Music / a fullscreen video and confirm Cinema vs Desktop auto-switch.
