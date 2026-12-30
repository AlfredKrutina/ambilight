# Manual QA checklist

Hardware required: Windows PC + AmbiLight lamp. Firmware changes need a flash before lamp-side checks.

1. 10× fast Alt-Tab from a fullscreen / borderless game to the desktop and back. LEDs should hold the last good colors, not flash black or jump to HOME.
2. Leave a static desktop or paused video for 5 minutes. No pulse around 700–1000 ms.
3. Play YouTube with sound. Mode stays Screen. No silent switch to Cinema/Music.
4. Restart the app and the PC. Brightness is remembered, `auto_switch` stays off unless previously saved on, no error popup, overlay does not stay on screen.
5. Unplug and replug USB with a known lamp IP. Traffic should move USB → Wi-Fi → USB without a mode change.
6. Lock the PC (`Win+L`), sleep/wake, turn the monitor off. LEDs go dark after about 400 ms and restore quietly after unlock.
7. Open the Pásky tab. Live Ambilight continues unless you start an explicit chase/preview.
8. Toggle HDR ↔ SDR if the monitor supports HDR. No white strobe, capture recovers.
9. Open `%APPDATA%\AmbiLightV2\engine.log`. Transitions should be readable, without log spam.

Firmware flash, only after you ask for it:

```text
idf.py -p PORT flash
```

from `v2/firmware` after ESP-IDF export.
