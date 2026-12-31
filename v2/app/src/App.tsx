import {
  memo,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type MutableRefObject,
  type ReactNode,
} from "react";
import {
  Activity,
  AudioLines,
  Clapperboard,
  Cpu,
  Gamepad2,
  House,
  Lamp,
  Monitor,
  Moon,
  Music,
  Pause,
  Plus,
  Power,
  Speaker,
  Zap,
  Settings as SettingsIcon,
  Sun,
  Wifi,
} from "lucide-react";
import { api, deviceId, lampTitle, ledCountOrUnset, type AppConfig, type Device, type ScanLamp, type ScanMargins, type Status } from "./api";
import { CanvasWizard } from "./Canvas";
import { ScanAreaCard } from "./ScanArea";
import { SetupWizard } from "./SetupWizard";
import { GlassSlider } from "./GlassSlider";
import { LightScrubber } from "./controls/LightScrubber";
import { ColorWarmthPad } from "./controls/ColorWarmthPad";
import { MacroEnergy } from "./controls/MacroEnergy";
import { rgbToHsv, UndoStack } from "./controls/headless";
import { copy, type Lang } from "./i18n";
import { LiquidSegmentedControl, LiquidSwitch, usePrefers } from "./liquid";
import { IconBtn, Toast, useEscape, usePaused } from "./ui";

type Tab = "home" | "devices" | "settings";
type Theme = "light" | "dark" | "auto";
type Glass = "full" | "lite";
type Mode = "light" | "screen" | "music";
type Scene = "movie" | "gaming" | "desktop" | "home" | "cinema" | "neutral";
type MusicProfile = "pulse" | "spectrum" | "bass" | "ambient";
type LightProfile = "warm" | "night" | "custom";

const PREFS_KEY = "ambilight-v2-prefs";
const POLL_MS = 500;

type Prefs = {
  lang: Lang;
  theme: Theme;
  glass: Glass;
};

function loadPrefs(): Prefs {
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (raw) return { lang: "en", theme: "dark", glass: "full", ...JSON.parse(raw) };
  } catch {
    /* ignore */
  }
  return { lang: "en", theme: "dark", glass: "full" };
}

function resolveTheme(theme: Theme): "light" | "dark" {
  if (theme !== "auto") return theme;
  const h = new Date().getHours();
  return h >= 19 || h < 7 ? "dark" : "light";
}

function kelvinToRgb(k: number): [number, number, number] {
  const t = Math.max(2700, Math.min(6500, k)) / 100;
  const r = t <= 66 ? 255 : Math.min(255, 329.698727446 * (t - 60) ** -0.1332047592);
  const g =
    t <= 66
      ? Math.min(255, 99.4708025861 * Math.log(t) - 161.1195681661)
      : Math.min(255, 288.1221695283 * (t - 60) ** -0.0755148492);
  const b = t >= 66 ? 255 : t <= 19 ? 0 : Math.min(255, 138.5177312231 * Math.log(t - 10) - 305.0447927307);
  return [Math.round(r), Math.round(g), Math.round(b)];
}


export default function App() {
  const prefs0 = useMemo(loadPrefs, []);
  const [tab, setTab] = useState<Tab>("home");
  const [lang, setLang] = useState<Lang>(prefs0.lang);
  const [theme, setTheme] = useState<Theme>(prefs0.theme);
  const [glass, setGlass] = useState<Glass>(prefs0.glass);
  const [power, setPower] = useState(true);
  const [bri, setBri] = useState(40);
  const [mode, setMode] = useState<Mode>("screen");
  const [scene, setScene] = useState<Scene>("desktop");
  const [kelvin, setKelvin] = useState(4000);
  const [hue, setHue] = useState(28);
  const [sat, setSat] = useState(0.72);
  const [energy, setEnergy] = useState(70);
  const [musicProfile, setMusicProfile] = useState<MusicProfile>("spectrum");
  const [lightProfile, setLightProfile] = useState<LightProfile>("custom");
  const [status, setStatus] = useState<Status | null>(null);
  const autoSwitch = status?.auto_switch === true;
  const [devices, setDevices] = useState<Device[]>([]);
  const [selected, setSelected] = useState<string>("");
  const [showStatus, setShowStatus] = useState(false);
  const [addOpen, setAddOpen] = useState(false);
  const [wizardOpen, setWizardOpen] = useState(false);
  const wizardAuto = useRef(false);
  const [scanBusy, setScanBusy] = useState(false);
  const [scanDone, setScanDone] = useState(false);
  const [scanLamps, setScanLamps] = useState<ScanLamp[]>([]);
  const [scanIp, setScanIp] = useState("");
  const [engineOk, setEngineOk] = useState(false);
  const [toast, setToast] = useState<{ message: string; retry?: () => void } | null>(null);
  const [otaBusy, setOtaBusy] = useState(false);
  const [otaMsg, setOtaMsg] = useState("");
  const dragging = useRef(false);
  const lastSnap = useRef("");
  const pollSeq = useRef(0);
  const holdUntil = useRef(0);
  const holdPower = useRef<boolean | null>(null);
  const holdMode = useRef<Mode | null>(null);
  const holdBri = useRef<number | null>(null);
  const briHoldUntil = useRef(0);
  const holdScene = useRef<Scene | null>(null);
  const t = copy[lang];
  const applied = resolveTheme(theme);
  const { reducedTransparency } = usePrefers();
  const glassMode: Glass = reducedTransparency ? "lite" : glass;
  usePaused();
  const [overlayOn, setOverlayOn] = useState(false);
  const [ledZones, setLedZones] = useState(false);
  const [scanMon, setScanMon] = useState("");
  const [scanMargins, setScanMargins] = useState<Record<string, ScanMargins>>({});
  const [highlightSide, setHighlightSide] = useState("");
  const overlayIdle = useRef(Date.now());
  const undoRef = useRef(new UndoStack<Record<string, ScanMargins>>({}));
  useEscape(() => {
    if (overlayOn) {
      setOverlayOn(false);
      api.overlay({ on: false }).catch(() => undefined);
    } else if (wizardOpen) {
      setWizardOpen(false);
      api.wizard(false).catch(() => undefined);
    }
    else if (addOpen) setAddOpen(false);
    else setShowStatus(false);
  }, showStatus || addOpen || wizardOpen || overlayOn);

  const fail = useCallback(
    (retry?: () => void) => {
      setToast({ message: t.error, retry });
    },
    [t.error],
  );

  const runScan = useCallback(
    (ip?: string) => {
      setScanBusy(true);
      setScanDone(false);
      api
        .scanLamps(ip)
        .then((r) => setScanLamps(r.lamps || []))
        .catch(() => fail(() => runScan(ip)))
        .finally(() => {
          setScanBusy(false);
          setScanDone(true);
        });
    },
    [fail],
  );

  const openAddLamp = () => {
    setShowStatus(false);
    setAddOpen(false);
    setWizardOpen(true);
    api.wizard(true).catch(() => undefined);
  };

  const addFoundLamp = (id: string) => {
    api
      .addLamp(id)
      .then(async (r) => {
        if (!r.ok) {
          fail(() => addFoundLamp(id));
          return;
        }
        const d = await api.devices();
        setDevices(d);
        setSelected(id);
        setTab("devices");
        setScanLamps((prev) => prev.map((lamp) => (deviceId(lamp) === id ? { ...lamp, saved: true } : lamp)));
      })
      .catch(() => fail(() => addFoundLamp(id)));
  };

  useEffect(() => {
    document.documentElement.dataset.theme = applied;
    document.documentElement.dataset.glass = glassMode;
    document.documentElement.lang = lang;
    localStorage.setItem(PREFS_KEY, JSON.stringify({ lang, theme, glass }));
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow().setTheme(applied))
      .catch(() => undefined);
  }, [applied, glassMode, lang, theme, glass]);

  useEffect(() => {
    let alive = true;
    let ticks = 0;
    const tick = async () => {
      const my = ++pollSeq.current;
      try {
        const s = await api.status();
        if (!alive || my !== pollSeq.current) return;
        setEngineOk(true);
        const snap = JSON.stringify(s);
        if (snap !== lastSnap.current) {
          lastSnap.current = snap;
          setStatus(s);
          const holding = Date.now() < holdUntil.current;
          if (!holding || holdPower.current === null || s.power === holdPower.current) {
            setPower(s.power);
            if (s.power === holdPower.current) holdPower.current = null;
          }
          if (!dragging.current && Date.now() >= briHoldUntil.current && (!holding || holdBri.current === null || s.brightness === holdBri.current)) {
            setBri(s.brightness);
            if (s.brightness === holdBri.current) holdBri.current = null;
          }
          const nextMode: Mode | null =
            s.ui_mode === "light" || s.ui_mode === "screen" || s.ui_mode === "music"
              ? s.ui_mode
              : s.ui_mode === "pc"
                ? "screen"
                : null;
          if (nextMode) {
            if (!holding || holdMode.current === null || nextMode === holdMode.current) {
              setMode(nextMode);
              if (nextMode === holdMode.current) holdMode.current = null;
            }
          }
          if (
            s.scene === "movie" ||
            s.scene === "cinema" ||
            s.scene === "gaming" ||
            s.scene === "desktop" ||
            s.scene === "neutral" ||
            s.scene === "home"
          ) {
            if (!holding || holdScene.current === null || s.scene === holdScene.current) {
              setScene(s.scene === "cinema" ? "movie" : s.scene === "neutral" ? "desktop" : s.scene);
              if (s.scene === holdScene.current) holdScene.current = null;
            }
          }
          if (s.kelvin) setKelvin(s.kelvin);
          if (s.color && s.color.length >= 3) {
            const hsv = rgbToHsv(s.color[0], s.color[1], s.color[2]);
            setHue(hsv.h);
            setSat(hsv.s);
          }
          if (typeof s.music_energy === "number") setEnergy(s.music_energy);
          if (s.music_profile === "pulse" || s.music_profile === "spectrum" || s.music_profile === "bass" || s.music_profile === "ambient") {
            setMusicProfile(s.music_profile);
          }
          if (s.light_profile === "warm" || s.light_profile === "night" || s.light_profile === "custom") {
            setLightProfile(s.light_profile);
          }
          if (s.selected) setSelected(s.selected);
        }
        if (ticks % 10 === 0) {
          const d = await api.devices();
          if (!alive || my !== pollSeq.current) return;
          setDevices(d);
          if (!selected && d[0]) {
            const usbV2 = d.find((lamp) => lamp.v2 && lamp.usb_path);
            setSelected(deviceId(usbV2 || d.find((lamp) => lamp.v2) || d[0]));
          } else if (selected && !d.some((lamp) => deviceId(lamp) === selected)) {
            const alias = d.find((lamp) => lamp.legacy_id === selected || deviceId(lamp) === selected);
            if (alias) setSelected(deviceId(alias));
          }
        }
        ticks += 1;
      } catch {
        if (alive) setEngineOk(false);
      }
    };
    tick();
    const id = window.setInterval(tick, POLL_MS);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [selected]);

  const armHold = (ms = 900) => {
    holdUntil.current = Date.now() + ms;
  };

  const togglePower = () => {
    const next = !power;
    holdPower.current = next;
    armHold();
    setPower(next);
    api.power(next).catch(() => {
      holdPower.current = null;
      setPower(!next);
      fail(() => togglePower());
    });
  };

  const onMode = (next: Mode) => {
    holdMode.current = next;
    armHold();
    setMode(next);
    api.mode(next).catch(() => fail(() => onMode(next)));
  };

  const onScene = (next: Scene) => {
    holdScene.current = next;
    armHold();
    setScene(next);
    api.scene(next).catch(() => fail(() => onScene(next)));
  };

  const onMusicProfile = (next: MusicProfile) => {
    setMusicProfile(next);
    setMode("music");
    api.musicProfile(next).catch(() => fail(() => onMusicProfile(next)));
  };

  const onLightProfile = (next: "warm" | "night") => {
    setLightProfile(next);
    setMode("light");
    api
      .lightProfile(next)
      .then((r) => {
        if (r.kelvin) setKelvin(r.kelvin);
        if (r.color && r.color.length >= 3) {
          const hsv = rgbToHsv(r.color[0], r.color[1], r.color[2]);
          setHue(hsv.h);
          setSat(hsv.s);
          document.documentElement.style.setProperty("--led-glow", `rgb(${r.color[0]} ${r.color[1]} ${r.color[2]})`);
        }
      })
      .catch(() => fail(() => onLightProfile(next)));
  };

  const runOta = (id?: string) => {
    setTab("devices");
    setOtaBusy(true);
    setOtaMsg(t.otaRunning);
    api
      .legacyOta(id)
      .then((r) => {
        setOtaMsg(r.ok ? `${t.otaOk}: ${r.message}` : `${r.usb_fallback ? t.otaUsb + ". " : ""}${r.message}`);
        if (!r.ok) fail(() => runOta(id));
        else if (id) setSelected(id.startsWith("AF") ? `al-${id.slice(2).toLowerCase()}` : id);
      })
      .catch(() => {
        setOtaMsg(t.error);
        fail(() => runOta(id));
      })
      .finally(() => setOtaBusy(false));
  };

  const [monitors, setMonitors] = useState<
    { id: string; x: number; y: number; w: number; h: number; logicalW?: number; logicalH?: number; screenX?: number; screenY?: number; aspectLabel?: string; resolution?: string }[]
  >([{ id: "primary", x: 24, y: 40, w: 320, h: 180, logicalW: 1920, logicalH: 1080, screenX: 0, screenY: 0, aspectLabel: "16:9", resolution: "1920×1080" }]);
  useEffect(() => {
    api
      .monitors()
      .then((list) => {
        if (!list.length) return;
        const usable = list.filter((m) => m.logical_w >= 1280 || m.logical_h >= 720);
        const shown = usable.length ? usable : list;
        setMonitors(
          shown.map((m, i) => ({
            id: m.monitor_stable_id || `mon-${i}`,
            x: 24,
            y: 40,
            w: m.logical_w,
            h: m.logical_h,
            logicalW: m.logical_w,
            logicalH: m.logical_h,
            screenX: m.logical_x ?? 0,
            screenY: m.logical_y ?? 0,
            resolution: `${m.logical_w}×${m.logical_h}`,
          })),
        );
        setScanMon((cur) => cur || shown[0].monitor_stable_id || "mon-0");
      })
      .catch(() => undefined);
  }, [engineOk]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey && e.shiftKey && (e.key === "S" || e.key === "s")) {
        e.preventDefault();
        overlayIdle.current = Date.now();
        setOverlayOn((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!(e.ctrlKey || e.metaKey)) return;
      if (e.key === "z" || e.key === "Z") {
        e.preventDefault();
        const prev = undoRef.current.undo();
        if (prev) setScanMargins(prev);
      } else if (e.key === "y" || e.key === "Y") {
        e.preventDefault();
        const next = undoRef.current.redo();
        if (next) setScanMargins(next);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  useEffect(() => {
    if (!engineOk) return;
    const id = window.setTimeout(() => {
      api
        .overlay({ on: overlayOn, highlight: highlightSide, led_dots: ledZones })
        .then((r) => {
          if (overlayOn && r && r.affinity_ok === false) {
            setToast({ message: t.scanWarnCapture });
          }
        })
        .catch(() => undefined);
    }, overlayOn ? 32 : 0);
    return () => window.clearTimeout(id);
  }, [engineOk, overlayOn, highlightSide, ledZones, scanMargins, t.scanWarnCapture]);

  const lamps = devices;
  const selectedLamp = lamps.find((d) => deviceId(d) === selected) || lamps[0];
  useEffect(() => {
    if (!engineOk || wizardAuto.current) return;
    const current = lamps.find((d) => deviceId(d) === selected);
    if (!current || !current.v2) return;
    const usbOnly = !!current.usb_path && !current.ip;
    if (!usbOnly && !current.led_count_pending && !!current.ip && !ledCountOrUnset(current.led_count)) {
      wizardAuto.current = true;
      setWizardOpen(true);
      api.wizard(true).catch(() => undefined);
    }
  }, [engineOk, lamps, selected]);
  const legacy = !!(selectedLamp && (!selectedLamp.v2 || selectedLamp.needs_update));
  const txHz = status?.tx_fps;
  const rxHz = status?.rx_fps;
  const profileKey = (status?.profile || status?.activity || "neutral").toLowerCase();
  const profileLabel =
    profileKey === "cinema" || profileKey === "movie"
      ? t.cinema
      : profileKey === "gaming"
        ? t.gaming
        : profileKey === "idle"
          ? t.actIdle
          : t.neutral;
  const musicProfileLabel =
    musicProfile === "pulse" ? t.pulse : musicProfile === "bass" ? t.bass : musicProfile === "ambient" ? t.ambient : t.spectrum;
  const lightProfileLabel = lightProfile === "warm" ? t.warm : lightProfile === "night" ? t.night : t.light;
  const autoPaused = !!status?.auto_paused;

  return (
    <div className="app">
      <header className="topbar" data-tauri-drag-region>
        <div className="brand" data-tauri-drag-region>
          <span className="brand-mark" />
          AmbiLight
        </div>
        <LiquidSegmentedControl
          className="nav-pill"
          ariaLabel="nav"
          value={tab}
          onChange={setTab}
          options={[
            {
              id: "home",
              ariaLabel: t.home,
              label: (
                <>
                  <House size={16} fill={tab === "home" ? "currentColor" : "none"} />
                  <span>{t.home}</span>
                </>
              ),
            },
            {
              id: "devices",
              ariaLabel: t.devices,
              label: (
                <>
                  <Monitor size={16} fill={tab === "devices" ? "currentColor" : "none"} />
                  <span>{t.devices}</span>
                </>
              ),
            },
            {
              id: "settings",
              ariaLabel: t.settings,
              label: (
                <>
                  <SettingsIcon size={16} fill={tab === "settings" ? "currentColor" : "none"} />
                  <span>{t.settings}</span>
                </>
              ),
            },
          ]}
        />
        <div className="top-right">
          <button
            className={`power-btn power-toggle${power ? " on" : " off"}`}
            title={power ? t.off : t.on}
            aria-label={power ? t.poweredOn : t.poweredOff}
            aria-pressed={power}
            onClick={togglePower}
          >
            <Power size={16} fill={power ? "currentColor" : "none"} />
            <span>{power ? t.poweredOn : t.poweredOff}</span>
          </button>
          <button
            className={`online-pill glass-pill${engineOk ? "" : " off"}`}
            aria-label={engineOk ? t.online : t.offline}
            onClick={() => setShowStatus((v) => !v)}
          >
            <span className="dot" />
            {!engineOk
              ? t.waitingEngine
              : !power
                ? t.poweredOff
                : status?.capture_error
                  ? t.recoveringCapture
                  : status?.transport === "Usb" || status?.active_transport === "usb"
                    ? t.runningUsb
                    : status?.transport || status?.ip
                      ? t.runningWifi
                      : t.waitingLamp}
          </button>
          <IconBtn
            label={t.theme}
            onClick={() => setTheme(applied === "dark" ? "light" : "dark")}
          >
            {applied === "dark" ? <Sun size={16} /> : <Moon size={16} />}
          </IconBtn>
          <WindowControls t={t} />
          {showStatus && (
            <div className="status-pop glass-pill">
              <strong>{t.quickStatus}</strong>
              <div><span>{t.rssi}</span><span>{status?.rssi != null && status.rssi < 0 ? status.rssi : "—"}</span></div>
              <div><span>{t.rtt}</span><span>{status?.transport === "Usb" ? t.rttLocal : status?.rtt_ms != null && status.rtt_ms > 0 ? `${status.rtt_ms} ms` : "—"}</span></div>
              <div><span>{t.cpu}</span><span>{status ? `${status.engine_cpu_pct.toFixed(1)}%` : "—"}</span></div>
              <div><span>{t.ram}</span><span>{status ? `${status.engine_ram_mb.toFixed(0)} MB` : "—"}</span></div>
              <div><span>{t.ip}</span><span>{status?.ip ? status.ip : "—"}</span></div>
              <div>
                <span>{t.transport}</span>
                <span>{status?.transport === "Usb" ? t.usb : status?.transport ? t.wifi : "—"}</span>
              </div>
              <div><span>{t.activeOwner}</span><span>{status?.active_owner ?? "—"}</span></div>
              <div><span>{t.dropReason}</span><span>{status?.last_drop_reason || "none"}</span></div>
              <div><span>{t.ledCount}</span><span>{selectedLamp && ledCountOrUnset(selectedLamp.led_count) ? `${selectedLamp.led_count}${selectedLamp.led_count_pending ? ` · ${t.pendingSync}` : ""}` : "—"}</span></div>
              <div><span>{t.txFps}</span><span>{txHz == null ? "—" : `${txHz} Hz`}</span></div>
              <div><span>{t.captureMs}</span><span>{status?.capture_ms != null ? `${status.capture_ms.toFixed(1)} ms` : "—"}</span></div>
              <div><span>{t.mapMs}</span><span>{status?.map_ms != null ? `${status.map_ms.toFixed(1)} ms` : "—"}</span></div>
              <div><span>{t.sendMs}</span><span>{status?.send_ms != null ? `${status.send_ms.toFixed(1)} ms` : "—"}</span></div>
              <div><span>{t.rxFps}</span><span>{rxHz == null ? "—" : rxHz === 0 ? t.rxZero : `${rxHz} Hz`}</span></div>
              <div><span>kbps</span><span>{status?.kbps ?? "—"}</span></div>
              <div><span>pkt B</span><span>{status?.avg_packet_bytes ?? "—"}</span></div>
              <div><span>delta</span><span>{status?.delta_ratio != null ? status.delta_ratio.toFixed(2) : "—"}</span></div>
              <div><span>{t.droppedSeq}</span><span>{status?.dropped_seq ?? "—"}</span></div>
              <div><span>{t.crcErr}</span><span>{status?.crc_err ?? "—"}</span></div>
              <div><span>{t.lateFrames}</span><span>{status?.late_frames ?? "—"}</span></div>
              <div><span>{t.maxGap}</span><span>{status?.max_gap_ms != null ? `${status.max_gap_ms} ms` : "—"}</span></div>
              <button
                className="tiny"
                onClick={() => api.reconnect().catch(() => fail(() => api.reconnect().catch(() => undefined)))}
              >
                {t.reconnect}
              </button>
            </div>
          )}
        </div>
      </header>

      <section className={`view home${tab === "home" ? " active" : ""}`} hidden={tab !== "home"}>
          <HeroStage
            t={t}
            power={power}
            bri={bri}
            mode={mode}
            kelvin={kelvin}
            hue={hue}
            sat={sat}
            energy={energy}
            lamps={lamps}
            selected={selected}
            txHz={txHz}
            rxHz={rxHz}
            engineOk={engineOk}
            dragging={dragging}
            onBri={(v) => {
              holdBri.current = v;
              briHoldUntil.current = Date.now() + 300;
              armHold();
              setBri(v);
            }}
            onMode={onMode}
            onFail={fail}
            onSelect={(id) => {
              setSelected(id);
              api.select(id).catch(() => fail());
            }}
            onKelvin={(k) => {
              setKelvin(k);
              setLightProfile("custom");
              const [r, g, b] = kelvinToRgb(k);
              document.documentElement.style.setProperty("--led-glow", `rgb(${r} ${g} ${b})`);
              api.color(r, g, b, k).catch(() => fail());
            }}
            onHsv={(h, s, rgb) => {
              setHue(h);
              setSat(s);
              setLightProfile("custom");
              document.documentElement.style.setProperty("--led-glow", `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]})`);
              api.color(rgb[0], rgb[1], rgb[2]).catch(() => fail());
            }}
            onSwatch={(rgb) => {
              setLightProfile("custom");
              document.documentElement.style.setProperty("--led-glow", `rgb(${rgb[0]} ${rgb[1]} ${rgb[2]})`);
              api.color(rgb[0], rgb[1], rgb[2]).catch(() => fail());
            }}
            onEnergy={(v) => {
              setEnergy(v);
              api.musicEnergy(v).catch(() => undefined);
            }}
          />
          <aside className="side">
            <div className="scenes">
              {mode === "music" ? (
                <>
                  <SceneCard
                    active={musicProfile === "pulse"}
                    name={t.pulse}
                    datum=""
                    icon={<Activity size={22} />}
                    onClick={() => onMusicProfile("pulse")}
                  />
                  <SceneCard
                    active={musicProfile === "spectrum"}
                    name={t.spectrum}
                    datum=""
                    icon={<AudioLines size={22} />}
                    onClick={() => onMusicProfile("spectrum")}
                  />
                  <SceneCard
                    active={musicProfile === "bass"}
                    name={t.bass}
                    datum=""
                    icon={<Speaker size={22} />}
                    onClick={() => onMusicProfile("bass")}
                  />
                  <SceneCard
                    active={musicProfile === "ambient"}
                    name={t.ambient}
                    datum=""
                    icon={<Moon size={22} />}
                    onClick={() => onMusicProfile("ambient")}
                  />
                </>
              ) : mode === "light" ? (
                <>
                  <SceneCard
                    active={lightProfile === "warm"}
                    name={t.warm}
                    datum=""
                    icon={<Sun size={22} />}
                    onClick={() => onLightProfile("warm")}
                  />
                  <SceneCard
                    active={lightProfile === "night"}
                    name={t.night}
                    datum=""
                    icon={<Moon size={22} />}
                    onClick={() => onLightProfile("night")}
                  />
                  <SceneCard
                    active={scene === "home"}
                    name={t.syncHome}
                    datum=""
                    icon={<House size={22} />}
                    onClick={() => onScene("home")}
                  />
                </>
              ) : (
                <>
                  <SceneCard
                    active={mode === "screen" && (autoPaused ? scene === "desktop" || scene === "neutral" : profileKey === "neutral" || profileKey === "desktop")}
                    name={t.neutral}
                    datum=""
                    icon={<Monitor size={22} />}
                    hint={{ title: t.neutral, body: t.hintNeutral, hz: `${t.hintHz}: ${status?.performance === "eco" ? 20 : 60}`, ema: `${t.hintEma}: 50 ms`, bars: `${t.hintBars}: ${t.no}`, fast: false }}
                    onClick={() => onScene("neutral")}
                  />
                  <SceneCard
                    active={mode === "screen" && (autoPaused ? scene === "gaming" : profileKey === "gaming")}
                    name={t.gaming}
                    datum=""
                    icon={<Gamepad2 size={22} />}
                    hint={{ title: t.gaming, body: t.hintGaming, hz: `${t.hintHz}: 60`, ema: `${t.hintEma}: 0 ms`, bars: `${t.hintBars}: ${t.no}`, fast: true }}
                    onClick={() => onScene("gaming")}
                  />
                  <SceneCard
                    active={mode === "screen" && (autoPaused ? scene === "movie" || scene === "cinema" : profileKey === "cinema" || profileKey === "movie")}
                    name={t.cinema}
                    datum=""
                    icon={<Clapperboard size={22} />}
                    hint={{ title: t.cinema, body: t.hintCinema, hz: `${t.hintHz}: 30`, ema: `${t.hintEma}: 130 ms`, bars: `${t.hintBars}: ${t.yes}`, fast: false }}
                    onClick={() => onScene("cinema")}
                  />
                  <SceneCard
                    active={scene === "home"}
                    name={t.syncHome}
                    datum=""
                    icon={<House size={22} />}
                    onClick={() => onScene("home")}
                  />
                </>
              )}
            </div>
            <div className={`auto-card${autoSwitch ? "" : " auto-card-quiet"}`}>
              {autoSwitch ? (
              <span>
                {engineOk
                  ? `${autoPaused ? t.manual : t.auto} · ${
                      mode === "screen" ? profileLabel : mode === "light" ? lightProfileLabel : musicProfileLabel
                    }`
                  : t.offline}
              </span>
              ) : null}
              <div style={{ display: "flex", gap: 6 }}>
                {legacy && (
                  <button className="tiny" onClick={() => runOta()} disabled={otaBusy}>
                    {otaBusy ? t.otaRunning : t.upgrade}
                  </button>
                )}
                {autoSwitch && autoPaused && mode === "screen" ? (
                  <button className="tiny" onClick={() => api.override(false).catch(() => fail())}>
                    {t.backToAuto}
                  </button>
                ) : autoSwitch && autoPaused ? (
                  <button className="tiny" onClick={() => api.override(false).catch(() => fail())}>
                    {t.resume}
                  </button>
                ) : autoSwitch ? (
                  <button
                    className="tiny icon-only"
                    title={t.pauseAuto}
                    aria-label={t.pauseAuto}
                    onClick={() => api.override(true).catch(() => fail())}
                  >
                    <Pause size={14} />
                  </button>
                ) : null}
              </div>
              <button
                className={`tiny icon-only${overlayOn ? " active" : ""}`}
                title={overlayOn ? t.scanOverlayOn : t.scanOverlay}
                aria-label={t.scanOverlay}
                onClick={() => setOverlayOn((v) => !v)}
              >
                <Monitor size={16} />
              </button>
              {(mode === "screen" || mode === "music") && (
                <span className="diag-line">
                  {status?.transport === "Usb" || status?.active_transport === "usb" ? t.runningUsb : t.runningWifi}
                </span>
              )}
            </div>
          </aside>
      </section>

      <section className={`view devices${tab === "devices" ? " active" : ""}`} hidden={tab !== "devices"}>
          <div className="device-list">
            <button className="tiny add-lamp-cta" onClick={openAddLamp}>
              <Plus size={14} /> {t.addLamp}
            </button>
            {lamps.length === 0 && (
              <article className="device-card empty">
                <Wifi size={18} />
                <strong>{engineOk ? t.emptyDevices : t.offline}</strong>
                {engineOk && (
                  <button className="tiny" onClick={openAddLamp}>
                    {t.addLamp}
                  </button>
                )}
              </article>
            )}
            {otaMsg && (
              <article className="device-card">
                <strong>{otaBusy ? t.otaRunning : t.upgrade}</strong>
                <div>{otaMsg}</div>
                <div className="inline-engine">{t.otaHint}</div>
              </article>
            )}
            {lamps.map((d, i) => {
              const id = deviceId(d) || `device-${i}`;
              return (
                <article key={id} className={`lamp-row${selected === id ? " active" : ""}`} onClick={() => { setSelected(id); api.select(id).catch(() => undefined); }}>
                  <strong>{lampTitle(d)}</strong>
                  <button className="icon-btn" aria-label={t.identify} title={t.identify} onClick={(e) => { e.stopPropagation(); api.identify(id).catch(() => fail()); }}>
                    <Zap size={16} />
                  </button>
                  <button className="icon-btn" aria-label={t.setupStrip} title={t.setupStrip} onClick={(e) => { e.stopPropagation(); setSelected(id); setWizardOpen(true); }}>
                    <SettingsIcon size={16} />
                  </button>
                </article>
              );
            })}
          </div>
          <div className="devices-main">
          <ScanAreaCard
            lang={lang}
            monitors={monitors.map((m) => ({
              id: m.id,
              logicalW: m.logicalW,
              logicalH: m.logicalH,
              logicalX: m.screenX,
              logicalY: m.screenY,
            }))}
            selectedId={scanMon || monitors[0]?.id || ""}
            onSelect={setScanMon}
            overlayOn={overlayOn}
            ledZones={ledZones}
            onOverlay={(on) => {
              overlayIdle.current = Date.now();
              setOverlayOn(on);
            }}
            onLedZones={setLedZones}
            onHighlight={setHighlightSide}
            onMargins={(id, margins) => {
              overlayIdle.current = Date.now();
              setScanMargins((prev) => {
                undoRef.current.push("scan", prev);
                return { ...prev, [id]: margins };
              });
            }}
          />
          <CanvasWizard
            monitors={monitors.map((m) => ({
              ...m,
              logicalX: m.screenX,
              logicalY: m.screenY,
            }))}
            lang={lang}
            lampName={selectedLamp ? lampTitle(selectedLamp) : ""}
            lampId={selectedLamp ? deviceId(selectedLamp) : ""}
            ledCount={selectedLamp ? ledCountOrUnset(selectedLamp.led_count) : null}
            variant="strips"
            wizardHold={wizardOpen}
            powerOn={power}
            live={tab === "devices" && !wizardOpen}
            canUpgrade={!!selectedLamp && (!selectedLamp.v2 || !!selectedLamp.needs_update)}
            scanMargins={scanMargins}
            highlightSide={highlightSide}
            onPickMonitor={setScanMon}
            onSetup={() => setWizardOpen(true)}
            onRename={() => {
              if (!selectedLamp) return;
              const name = window.prompt(t.renameLamp, lampTitle(selectedLamp));
              if (name != null) api.rename(deviceId(selectedLamp), name).catch(() => fail());
            }}
            onOta={() => selectedLamp && runOta(deviceId(selectedLamp))}
            onRemove={() => selectedLamp && api.removeLamp(deviceId(selectedLamp)).catch(() => fail())}
          />
          </div>
      </section>

      <section className={`view settings${tab === "settings" ? " active" : ""}`} hidden={tab !== "settings"}>
        <SettingsView
          t={t}
          lang={lang}
          theme={theme}
          glass={glass}
          status={status}
          onLang={setLang}
          onTheme={setTheme}
          onGlass={setGlass}
          onFail={fail}
        />
      </section>

      {wizardOpen && (
        <SetupWizard
          lang={lang}
          lamps={lamps}
          monitors={monitors.map((m) => ({
            ...m,
            logicalX: m.screenX,
            logicalY: m.screenY,
          }))}
          initialId={selected}
          onClose={() => {
            setWizardOpen(false);
            api.wizard(false).catch(() => undefined);
            api.devices().then(setDevices).catch(() => undefined);
          }}
          onFail={() => fail()}
        />
      )}

      {addOpen && (
        <div className="add-lamp-backdrop" onClick={() => setAddOpen(false)}>
          <div
            className="add-lamp-pop glass-panel"
            role="dialog"
            aria-labelledby="add-lamp-title"
            onClick={(e) => e.stopPropagation()}
          >
            <div className="add-lamp-head">
              <strong id="add-lamp-title">{t.addLampTitle}</strong>
              <button type="button" className="tiny" onClick={() => setAddOpen(false)}>
                {t.close}
              </button>
            </div>
            <p className="add-lamp-hint">{t.addLampHint}</p>
            <div className="add-lamp-ip">
              <input
                value={scanIp}
                onChange={(e) => setScanIp(e.target.value)}
                placeholder={t.manualIp}
                aria-label={t.manualIp}
              />
              <button className="tiny" disabled={scanBusy} onClick={() => runScan(scanIp)}>
                {scanIp.trim() ? t.probeIp : t.scanAgain}
              </button>
            </div>
            {scanBusy && (
              <div className="add-lamp-hint scan-busy">
                <span className="scan-spinner" aria-hidden />
                {t.scanning}
              </div>
            )}
            {!scanBusy && scanDone && scanLamps.length === 0 && <div className="add-lamp-hint">{t.noLampsFound}</div>}
            {!scanBusy && scanDone && scanLamps.length > 0 && (
              <div className="add-lamp-hint">{t.foundLamps.replace("{n}", String(scanLamps.length))}</div>
            )}
            <div className="add-lamp-list">
              {scanLamps.map((lamp, i) => {
                const id = deviceId(lamp) || `scan-${i}`;
                const link = lamp.usb_path || lamp.ip || "—";
                return (
                  <article key={id} className="device-card">
                    <strong>{lampTitle(lamp)}</strong>
                    <div className="inline-engine copyable">{id}</div>
                    <div>
                      {lamp.needs_update || !lamp.v2 ? t.needsUpdate : t.v2Fw} · {lamp.fw || "—"} · {link}
                      {` · ${ledCountOrUnset(lamp.led_count) ? `${lamp.led_count} LED` : t.ledUnset}${lamp.led_count_pending ? ` · ${t.pendingSync}` : ""}`}
                    </div>
                    <div className="add-lamp-actions">
                      <button className="tiny" onClick={() => api.identify(id).catch(() => fail())}>
                        {t.identify}
                      </button>
                      <input
                        defaultValue={lamp.display_name || ""}
                        placeholder={t.renameLamp}
                        aria-label={t.renameLamp}
                        onBlur={(e) => {
                          const name = e.target.value.trim();
                          if (name) api.rename(id, name).catch(() => fail());
                        }}
                      />
                    </div>
                    <div className="add-lamp-actions">
                      {lamp.saved ? (
                        <span className="add-lamp-saved">{t.alreadyAdded}</span>
                      ) : (
                        <button className="tiny" onClick={() => addFoundLamp(id)}>
                          <Plus size={14} /> {t.add}
                        </button>
                      )}
                      {!lamp.v2 && (
                        <button className="tiny" disabled={otaBusy} onClick={() => runOta(id)}>
                          {otaBusy ? t.otaRunning : t.upgrade}
                        </button>
                      )}
                    </div>
                  </article>
                );
              })}
            </div>
          </div>
        </div>
      )}

      {toast && (
        <Toast
          message={toast.message}
          retryLabel={t.retry}
          onRetry={toast.retry}
          onClose={() => setToast(null)}
        />
      )}
    </div>
  );
}

const HeroStage = memo(function HeroStage({
  t,
  power,
  bri,
  mode,
  kelvin,
  hue,
  sat,
  energy,
  lamps,
  selected,
  txHz,
  rxHz,
  engineOk,
  dragging,
  onBri,
  onMode,
  onFail,
  onSelect,
  onKelvin,
  onHsv,
  onSwatch,
  onEnergy,
}: {
  t: (typeof copy)[Lang];
  power: boolean;
  bri: number;
  mode: Mode;
  kelvin: number;
  hue: number;
  sat: number;
  energy: number;
  lamps: Device[];
  selected: string;
  txHz?: number | null;
  rxHz?: number | null;
  engineOk: boolean;
  dragging: MutableRefObject<boolean>;
  onBri: (v: number) => void;
  onMode: (m: Mode) => void;
  onFail: (retry?: () => void) => void;
  onSelect: (id: string) => void;
  onKelvin: (k: number) => void;
  onHsv: (h: number, s: number, rgb: [number, number, number]) => void;
  onSwatch: (rgb: [number, number, number]) => void;
  onEnergy: (v: number) => void;
}) {
  const ipcTimer = useRef<number | null>(null);
  const pending = useRef(bri);
  const [localBri, setLocalBri] = useState(bri);

  useEffect(() => {
    if (!dragging.current) {
      setLocalBri(bri);
      pending.current = bri;
    }
  }, [bri, dragging]);

  const sendBri = (v: number) => {
    const next = Math.round(v);
    pending.current = next;
    setLocalBri(next);
    dragging.current = true;
    if (ipcTimer.current) window.clearTimeout(ipcTimer.current);
    ipcTimer.current = window.setTimeout(() => {
      api.brightness(next).catch(() => onFail(() => api.brightness(next).catch(() => undefined)));
      onBri(next);
    }, 70);
  };
  const finishBri = (v: number) => {
    const next = Math.round(v);
    if (ipcTimer.current) window.clearTimeout(ipcTimer.current);
    api.brightness(next).catch(() => onFail(() => api.brightness(next).catch(() => undefined)));
    onBri(next);
    dragging.current = false;
  };

  const txLabel = txHz == null ? "—" : String(txHz);
  const rxLabel = rxHz == null ? "—" : String(rxHz);
  const badge =
    mode === "screen" || mode === "music"
      ? `TX: ${txLabel} Hz · RX: ${rxLabel} Hz${rxHz === 0 ? ` · ${t.rxZero}` : ""}`
      : "";

  return (
    <div className={`hero glass-panel ${power ? "" : "off"}`}>
      <div className="hero-top">
        <select
          className="lamp-select"
          value={selected || (lamps[0] ? deviceId(lamps[0]) : "")}
          onChange={(e) => onSelect(e.target.value)}
          aria-label={t.lamp}
        >
          {lamps.length === 0 && <option value="">{t.noDevice}</option>}
          {lamps.map((d, i) => {
            const id = deviceId(d) || `lamp-${i}`;
            return (
              <option key={id} value={id}>
                {lampTitle(d)}
              </option>
            );
          })}
        </select>
      </div>
      <div className="hero-center">
        <LightScrubber
          value={localBri}
          disabled={!engineOk}
          ariaLabel={t.brightness}
          onChange={sendBri}
          onDragStart={() => {
            dragging.current = true;
          }}
          onDragEnd={finishBri}
        />
      </div>
      <div className="hero-bottom">
        <LiquidSegmentedControl
          value={mode}
          onChange={onMode}
          options={[
            { id: "light", ariaLabel: t.light, label: <><Lamp size={15} fill={mode === "light" ? "currentColor" : "none"} /><span>{t.light}</span></> },
            { id: "screen", ariaLabel: t.screen, label: <><Monitor size={15} fill={mode === "screen" ? "currentColor" : "none"} /><span>{t.screen}</span></> },
            ...(mode === "music"
              ? [{ id: "music" as const, ariaLabel: t.music, label: <><Music size={15} fill="currentColor" /><span>{t.music}</span></> }]
              : []),
          ]}
        />
        {mode === "light" ? (
          <ColorWarmthPad
            hue={hue}
            sat={sat}
            kelvin={kelvin}
            hueLabel={t.hue}
            satLabel={t.saturation}
            kelvinLabel={t.kelvin}
            onHsv={onHsv}
            onKelvin={onKelvin}
            onPreview={(rgb) => onSwatch(rgb)}
            onCommitPalette={(rgb) => onSwatch(rgb)}
          />
        ) : mode === "music" ? (
          <>
            <MacroEnergy value={energy} pulse={0.4} label={t.energy} onChange={onEnergy} />
            <div className="mode-badge">{engineOk ? badge : t.syncingState}</div>
          </>
        ) : (
          <div className="mode-badge">{engineOk ? badge : t.syncingState}</div>
        )}
      </div>
    </div>
  );
});

function SceneCard({
  active,
  name,
  datum,
  icon,
  hint,
  onClick,
}: {
  active: boolean;
  name: string;
  datum: string;
  icon: ReactNode;
  hint?: { title: string; body: string; hz: string; ema: string; bars: string; fast: boolean };
  onClick: () => void;
}) {
  const [tip, setTip] = useState<{ x: number; y: number } | null>(null);
  const timer = useRef<number | null>(null);
  const origin = useRef({ x: 0, y: 0 });
  const clear = () => {
    if (timer.current) window.clearTimeout(timer.current);
    timer.current = null;
    setTip(null);
  };
  return (
    <button
      className={`scene${active ? " active" : ""}`}
      onClick={() => {
        clear();
        onClick();
      }}
      aria-pressed={active}
      aria-label={name}
      onPointerEnter={(e) => {
        if (!hint) return;
        origin.current = { x: e.clientX, y: e.clientY };
        const rect = e.currentTarget.getBoundingClientRect();
        timer.current = window.setTimeout(() => {
          const x = Math.min(window.innerWidth - 220, Math.max(8, rect.left));
          const y = Math.max(8, rect.top - 118);
          setTip({ x, y });
        }, 550);
      }}
      onPointerMove={(e) => {
        if (!tip && !timer.current) return;
        const dx = e.clientX - origin.current.x;
        const dy = e.clientY - origin.current.y;
        if (dx * dx + dy * dy > 64) clear();
      }}
      onPointerLeave={clear}
      onFocus={() => undefined}
    >
      <span className="scene-top">
        {icon}
      </span>
      <strong>{name}</strong>
      <span>{datum}</span>
      {tip && hint && (
        <span className="preset-tip" style={{ left: tip.x, top: tip.y }}>
          <strong>{hint.title}</strong>
          <em>{hint.body}</em>
          <span>{hint.hz}</span>
          <span>{hint.ema}</span>
          <span>{hint.bars}</span>
          <i className={hint.fast ? "curve fast" : "curve"} />
        </span>
      )}
    </button>
  );
}

function SettingsView({
  t,
  lang,
  theme,
  glass,
  status,
  onLang,
  onTheme,
  onGlass,
  onFail,
}: {
  t: (typeof copy)[Lang];
  lang: Lang;
  theme: Theme;
  glass: Glass;
  status: Status | null;
  onLang: (v: Lang) => void;
  onTheme: (v: Theme) => void;
  onGlass: (v: Glass) => void;
  onFail: (retry?: () => void) => void;
}) {
  const [cfg, setCfg] = useState<AppConfig | null>(null);
  const [logPath, setLogPath] = useState("");
  const [advanced, setAdvanced] = useState(false);
  const [haUrl, setHaUrl] = useState("");
  const [haToken, setHaToken] = useState("");
  const [tokenSet, setTokenSet] = useState(false);
  const [haMsg, setHaMsg] = useState("");
  const [checked, setChecked] = useState(false);
  const [startWin, setStartWin] = useState(true);
  const [startMin, setStartMin] = useState(true);
  const [autoSwitch, setAutoSwitch] = useState(false);
  const [wake, setWake] = useState("restore");
  const [perf, setPerf] = useState("auto");
  const [debugColorLog, setDebugColorLog] = useState(false);
  const [staticTestMsg, setStaticTestMsg] = useState("");
  const [staticTestBusy, setStaticTestBusy] = useState(false);

  useEffect(() => {
    api
      .config()
      .then((r) => {
        setCfg(r.config);
        setLogPath(r.log_path);
        setStartWin(r.config.start_with_windows);
        setStartMin(r.config.start_minimized);
        setAutoSwitch(r.config.auto_switch);
        setWake(r.config.wake || "restore");
        setPerf(r.config.performance || "auto");
        setDebugColorLog(!!r.config.debug_color_log);
        setHaUrl(r.config.ha_url || "");
      })
      .catch(() => undefined);
    api
      .haConfig()
      .then((h) => {
        setHaUrl(h.url || "");
        setTokenSet(h.token_set);
      })
      .catch(() => undefined);
  }, []);

  const persist = useCallback(
    (patch: Partial<AppConfig>) => {
      const next: AppConfig = {
        ha_url: haUrl,
        ha_entity: cfg?.ha_entity || "light.ambilight",
        ha_token_set: tokenSet,
        manual_ip: cfg?.manual_ip || "",
        startup_mode: cfg?.startup_mode === "pc" ? "screen" : cfg?.startup_mode || "screen",
        capture: cfg?.capture || "realistic",
        brightness_cap: cfg?.brightness_cap ?? 100,
        wake,
        start_with_windows: startWin,
        start_minimized: startMin,
        auto_switch: autoSwitch,
        performance: perf,
        debug_color_log: debugColorLog,
        ...patch,
      };
      setCfg(next);
      api.saveConfig(next).catch(() => onFail(() => persist(patch)));
    },
    [autoSwitch, cfg, debugColorLog, haUrl, onFail, perf, startMin, startWin, tokenSet, wake],
  );

  return (
    <div className="settings-col">
        <div className="settings-card">
          <h3>{t.appearance}</h3>
          <div className="row">
            <div className="row-left">{t.language}</div>
            <LiquidSegmentedControl
              compact
              value={lang}
              onChange={onLang}
              options={[
                { id: "en", label: "EN" },
                { id: "cs", label: "CS" },
              ]}
            />
          </div>
          <div className="row">
            <div className="row-left">{t.theme}</div>
            <LiquidSegmentedControl
              value={theme}
              onChange={onTheme}
              options={[
                { id: "light", label: t.themeLight },
                { id: "dark", label: t.themeDark },
                { id: "auto", label: t.themeAuto },
              ]}
            />
          </div>
          <div className="row">
            <div className="row-left">{t.glass}</div>
            <LiquidSegmentedControl
              compact
              value={glass}
              onChange={onGlass}
              options={[
                { id: "full", label: t.glassFull },
                { id: "lite", label: t.glassLite },
              ]}
            />
          </div>
        </div>

        <div className="settings-card">
          <h3>{t.behavior}</h3>
          <div className="row">
            <div className="row-left">{t.autoSwitch}</div>
            <LiquidSwitch
              label={t.autoSwitch}
              on={autoSwitch}
              onChange={(v) => {
                setAutoSwitch(v);
                persist({ auto_switch: v });
                api.override(!v).catch(() => onFail());
              }}
            />
          </div>
          <div className="row">
            <div className="row-left">
              <Cpu size={15} />
              {t.perf}
            </div>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span className="inline-engine">
                {t.engine}: {status ? `${status.engine_cpu_pct.toFixed(0)}%` : "—"} {t.cpu} ·{" "}
                {status ? `${status.engine_ram_mb.toFixed(0)} MB` : "—"}
              </span>
              <LiquidSegmentedControl
                value={perf}
                onChange={(v) => {
                  setPerf(v);
                  persist({ performance: v });
                  api.performance(v).catch(() => onFail());
                }}
                options={[
                  { id: "auto", label: t.perfAuto },
                  { id: "eco", label: t.perfEco },
                  { id: "smooth", label: t.perfSmooth },
                ]}
              />
            </div>
          </div>
        </div>

        <div className="settings-card">
          <h3>{t.system}</h3>
          <div className="row">
            <div className="row-left">{t.staticColorTest}</div>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              {staticTestMsg && <span className="inline-engine">{staticTestMsg}</span>}
              <button
                className="tiny"
                disabled={staticTestBusy || !!status?.hw_static_test}
                onClick={() => {
                  setStaticTestBusy(true);
                  api
                    .hwStaticTest()
                    .then((r) => {
                      setStaticTestMsg(r.ok ? t.staticColorTestOk : `${t.staticColorTestFail}${r.error ? `: ${r.error}` : ""}`);
                    })
                    .catch(() => {
                      setStaticTestMsg(t.staticColorTestFail);
                      onFail();
                    })
                    .finally(() => setStaticTestBusy(false));
                }}
              >
                {status?.hw_static_test
                  ? `${t.staticColorTestRunning} ${Math.ceil((status.hw_static_test_left_ms || 0) / 1000)}s`
                  : t.staticColorTest}
              </button>
            </div>
          </div>
          <div className="row">
            <div className="row-left">{t.updates}</div>
            <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
              <span className="inline-engine">{checked ? t.upToDate : `App ${status?.engine_version || "2.3.0"}`}</span>
              <button className="tiny" onClick={() => setChecked(true)}>
                {t.check}
              </button>
            </div>
          </div>
          <button className="row" onClick={() => setAdvanced((v) => !v)}>
            <div className="row-left">
              <SettingsIcon size={15} />
              {t.advanced}
            </div>
            <span>{advanced ? "▾" : "▸"}</span>
          </button>
          {advanced && (
            <div className="advanced-body">
              <div className="row">
                <div className="row-left">{t.startupMode}</div>
                <select
                  value={cfg?.startup_mode === "pc" ? "screen" : cfg?.startup_mode || "screen"}
                  onChange={(e) => persist({ startup_mode: e.target.value })}
                >
                  <option value="light">{t.light}</option>
                  <option value="screen">{t.screen}</option>
                  <option value="music">{t.music}</option>
                </select>
              </div>
              <div className="row">
                <div className="row-left">{t.briCap}</div>
                <div className="row-slider">
                  <GlassSlider
                    compact
                    min={10}
                    max={100}
                    value={cfg?.brightness_cap ?? 100}
                    snaps={[25, 50, 75, 100]}
                    ariaLabel={t.briCap}
                    format={(v) => `${Math.round(v)}%`}
                    onChange={(v) => persist({ brightness_cap: v })}
                  />
                </div>
              </div>
              <div className="row">
                <div className="row-left">{t.haUrl}</div>
                <input
                  type="text"
                  value={haUrl}
                  placeholder="http://homeassistant.local:8123"
                  onChange={(e) => setHaUrl(e.target.value)}
                />
              </div>
              <div className="row">
                <div className="row-left">{t.haToken}</div>
                <input
                  type="password"
                  value={haToken}
                  placeholder={tokenSet ? t.tokenSet : t.tokenMissing}
                  onChange={(e) => setHaToken(e.target.value)}
                />
              </div>
              <div className="row">
                <div className="row-left">{t.haSaveTest}</div>
                <div className="ha-actions">
                  <button
                    className="tiny"
                    onClick={() => {
                      api
                        .testHa(haUrl, haToken || undefined, cfg?.ha_entity)
                        .then((r) => {
                          setHaMsg(r.ok ? t.haOk : `${t.haFail}${r.error ? `: ${r.error}` : ""}`);
                          if (r.ok) {
                            setTokenSet(true);
                            setHaToken("");
                          }
                        })
                        .catch(() => {
                          setHaMsg(t.haFail);
                          onFail();
                        });
                    }}
                  >
                    {t.haSaveTest}
                  </button>
                  {haMsg && <span className="inline-engine">{haMsg}</span>}
                </div>
              </div>
              <div className="row">
                <div className="row-left">{t.debugColorLog}</div>
                <LiquidSwitch
                  label={t.debugColorLog}
                  on={debugColorLog}
                  onChange={(v) => {
                    setDebugColorLog(v);
                    persist({ debug_color_log: v });
                  }}
                />
              </div>
              <div className="row">
                <div className="row-left">{t.logPath}</div>
                <span className="inline-engine log-path">{logPath || "—"}</span>
              </div>
              <div className="row">
                <div className="row-left">{t.manualIp}</div>
                <input
                  type="text"
                  value={cfg?.manual_ip || ""}
                  onChange={(e) => persist({ manual_ip: e.target.value })}
                />
              </div>
              <div className="row">
                <div className="row-left">{t.restart}</div>
                <button className="tiny" onClick={() => window.location.reload()}>
                  {t.restart}
                </button>
              </div>
              <div className="row">
                <div className="row-left">{t.reset}</div>
                <button
                  className="tiny"
                  onClick={() => {
                    localStorage.removeItem(PREFS_KEY);
                    window.location.reload();
                  }}
                >
                  {t.reset}
                </button>
              </div>
            </div>
          )}
        </div>
    </div>
  );
}

function WindowControls({ t }: { t: (typeof copy)[Lang] }) {
  const run = (fn: "minimize" | "toggleMaximize" | "close") => {
    void import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => {
        const w = getCurrentWindow();
        if (fn === "minimize") return w.minimize();
        if (fn === "toggleMaximize") return w.toggleMaximize();
        return w.close();
      })
      .catch(() => undefined);
  };
  return (
    <div className="window-controls">
      <button type="button" aria-label={t.minimize} onClick={() => run("minimize")}>–</button>
      <button type="button" aria-label={t.maximize} onClick={() => run("toggleMaximize")}>□</button>
      <button type="button" aria-label={t.close} onClick={() => run("close")}>×</button>
    </div>
  );
}
