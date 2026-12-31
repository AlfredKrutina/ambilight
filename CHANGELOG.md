# Changelog

## 2.3.0 — 2026-12-31

AmbiLight V2 stability release.

- Screen capture and LED output stay split; static frames keepalive every 150 ms.
- DXGI `ACCESS_LOST` holds the last good frame and retries at 100/250/500/1000 ms.
- Default Screen path keeps `auto_switch` off and uses the Neutral profile.
- USB stays preferred over Wi-Fi, with a 1000 ms gate on both engine and firmware.
- Firmware holds the last colors for 5 s, then fades; explicit off is immediate exact zero.
- PC sleep restores the last Home Assistant state when HA is reachable, otherwise full OFF.
- Strip mapping follows the lamp LED count, including a 106 LED layout and start-corner edits.
- Config load remains compatible with existing `%APPDATA%\AmbiLightV2\config.json`.

Firmware in this release changed. Flash the lamp from `v2/firmware` with `idf.py -p PORT flash`. The lamp was not flashed while publishing this release.

## 2.1.0

Earlier V2 stability build on `fix/stability-core`. Not published as a GitHub Release.
