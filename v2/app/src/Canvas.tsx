import { useEffect, useMemo, useRef, useState } from "react";
import { MoreHorizontal, Pause, Play } from "lucide-react";
import { api, DEFAULT_MARGINS, type ScanMargins } from "./api";
import { clampMargins } from "./controls/headless";
import { copy, type Lang } from "./i18n";
import { GlassSlider } from "./GlassSlider";
import {
  aspectLabel,
  clampCornerLed,
  defaultCornerLeds,
  edgeLabels,
  edgeLedCounts,
  inset,
  isClosedShape,
  layoutMonitorsReal,
  ledNumberAt,
  nearCorner,
  orderedCorners,
  pointOnMappedPath,
  sanitizeCornerLeds,
  scaleCornerLeds,
  shapePoints,
  type Corner,
  type MonitorBox,
  type Shape,
  type StripLayout,
} from "./canvasGeom";

type Segment = {
  color: string;
  points: { x: number; y: number }[];
};

type SavedStrip = {
  device_id?: string;
  led_count?: number;
  layout?: StripLayout;
};

const COLORS = ["#ffb05c", "#f0d48a", "#7ad7f0", "#c084fc", "#34d399"];
const CORNER_LABEL: Record<Corner, string> = {
  tl: "Top-Left",
  tr: "Top-Right",
  br: "Bottom-Right",
  bl: "Bottom-Left",
};

function cornerUv(c: Corner): { u: number; v: number } {
  if (c === "tr") return { u: 1, v: 0 };
  if (c === "br") return { u: 1, v: 1 };
  if (c === "bl") return { u: 0, v: 1 };
  return { u: 0, v: 0 };
}

function asCorner(v: string | undefined, fallback: Corner): Corner {
  return v === "tr" || v === "br" || v === "bl" || v === "tl" ? v : fallback;
}

function asShape(v: string | undefined, fallback: Shape): Shape {
  return v === "ring" || v === "u" || v === "edge" || v === "l" || v === "bridge" || v === "desk" ? v : fallback;
}

export function buildLayout(
  shape: Shape,
  start: Corner,
  clockwise: boolean,
  ledCount: number,
  monitors: MonitorBox[],
  cornerLeds: number[],
  gapLeds: number,
): StripLayout {
  const names = orderedCorners(start, clockwise, shape);
  const mon = monitors[0]?.id || "m";
  const n = Math.max(1, ledCount);
  const closed = isClosedShape(shape);
  const leds = sanitizeCornerLeds(
    names.map((_, i) => cornerLeds[i] ?? 0),
    n,
    closed,
  );
  const corners = names.map((c, i) => {
    const uv = cornerUv(c);
    return {
      led_index: leds[i] ?? 0,
      monitor_stable_id: monitors[Math.min(i === names.length - 1 && shape === "bridge" ? 1 : 0, monitors.length - 1)]?.id || mon,
      corner: c,
      u: uv.u,
      v: uv.v,
    };
  });
  return {
    shape,
    clockwise,
    start_corner: start,
    start_led: leds[0] ?? 0,
    corner_1_led: leds[1] ?? 0,
    corner_2_led: leds[2] ?? leds[1] ?? 0,
    corner_3_led: leds[3] ?? 0,
    end_led: n - 1,
    gap_leds: gapLeds,
    monitor_ids: monitors.map((m) => m.id),
    corners,
  };
}

export function CanvasWizard({
  monitors,
  lang = "en",
  lampName,
  lampId,
  ledCount,
  preview = false,
  wizardHold = false,
  variant = "strips",
  freshLayout = false,
  seedLayout = null,
  canUpgrade,
  powerOn = true,
  live = true,
  onSetup,
  onRename,
  onOta,
  onRemove,
  onLayout,
  scanMargins,
  highlightSide,
  onPickMonitor,
}: {
  monitors: MonitorBox[];
  lang?: Lang;
  lampName?: string;
  lampId?: string;
  ledCount?: number | null;
  preview?: boolean;
  wizardHold?: boolean;
  variant?: "shape" | "corners" | "strips";
  freshLayout?: boolean;
  seedLayout?: StripLayout | null;
  canUpgrade?: boolean;
  powerOn?: boolean;
  live?: boolean;
  onSetup?: () => void;
  onRename?: () => void;
  onOta?: () => void;
  onRemove?: () => void;
  onLayout?: (layout: StripLayout) => void;
  scanMargins?: Record<string, ScanMargins>;
  highlightSide?: string;
  onPickMonitor?: (id: string) => void;
}) {
  const t = copy[lang];
  const wrap = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 640, h: 280 });
  const [shape, setShape] = useState<Shape>(() => asShape(seedLayout?.shape, "ring"));
  const [start, setStart] = useState<Corner>(() => asCorner(seedLayout?.start_corner, "bl"));
  const [clockwise, setClockwise] = useState(true);
  const [segments, setSegments] = useState<Segment[]>([]);
  const [chase, setChase] = useState(0);
  const [running, setRunning] = useState(false);
  const [menuOpen, setMenuOpen] = useState(false);
  const [gapLeds, setGapLeds] = useState(0);
  const [cornerLeds, setCornerLeds] = useState<number[]>([0, 19, 53, 72]);
  const [activeCorner, setActiveCorner] = useState(0);
  const [loaded, setLoaded] = useState(false);
  const chaseRef = useRef(chase);
  const runningRef = useRef(running);
  const shapeRef = useRef(shape);
  const cornerRef = useRef(cornerLeds);
  const activeRef = useRef(activeCorner);
  const skipDefault = useRef(false);
  const primed = useRef(false);
  const userAdjusted = useRef(false);
  const seededFromLayout = useRef(false);
  chaseRef.current = chase;
  runningRef.current = running;
  shapeRef.current = shape;
  cornerRef.current = cornerLeds;
  activeRef.current = activeCorner;

  const leds = ledCount && ledCount >= 1 && ledCount <= 1000 ? ledCount : 0;

  useEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const ro = new ResizeObserver(() => {
      const w = el.clientWidth;
      const h = el.clientHeight;
      setSize((prev) => (prev.w === w && prev.h === h ? prev : { w, h }));
    });
    ro.observe(el);
    setSize({ w: el.clientWidth, h: el.clientHeight });
    return () => ro.disconnect();
  }, []);

  const monitorsKey = monitors
    .map((m) => `${m.id}:${m.x}:${m.y}:${m.w}:${m.h}:${m.logicalW ?? ""}:${m.logicalH ?? ""}:${m.logicalX ?? m.screenX ?? ""}:${m.logicalY ?? m.screenY ?? ""}`)
    .join("|");
  const visibleMonitors = useMemo(() => {
    const real = monitors.filter((m) => (m.logicalW || m.w) >= 1280 || (m.logicalH || m.h) >= 720);
    return real.length ? real : monitors;
  }, [monitorsKey]);
  const laid = useMemo(() => layoutMonitorsReal(visibleMonitors, size.w, size.h), [visibleMonitors, size]);
  const laidKey = laid
    .map((m) => `${m.id}:${Math.round(m.w)}:${Math.round(m.h)}:${m.logicalW ?? ""}:${m.logicalH ?? ""}`)
    .join("|");
  const names = orderedCorners(start, clockwise, shape);
  const closed = isClosedShape(shape);

  useEffect(() => {
    if (!lampId || freshLayout) {
      if (primed.current) {
        setLoaded(true);
        return;
      }
      primed.current = true;
      if (seedLayout?.corners?.length) {
        skipDefault.current = true;
        userAdjusted.current = true;
        seededFromLayout.current = true;
        const nextShape = asShape(seedLayout.shape, "ring");
        const nextStart = asCorner(seedLayout.start_corner, "bl");
        const nextCw = seedLayout.clockwise !== false;
        setShape(nextShape);
        setStart(nextStart);
        setClockwise(nextCw);
        setGapLeds(seedLayout.gap_leds || 0);
        const nextNames = orderedCorners(nextStart, nextCw, nextShape);
        const seeded = nextNames.map((name, i) => seedLayout.corners.find((c) => c.corner === name)?.led_index ?? seedLayout.corners[i]?.led_index ?? 0);
        setCornerLeds(leds ? sanitizeCornerLeds(seeded, leds, isClosedShape(nextShape)) : seeded);
      } else {
        skipDefault.current = false;
        setShape("ring");
        setStart("bl");
        setClockwise(true);
      }
      setLoaded(true);
      return;
    }
    let alive = true;
    primed.current = false;
    skipDefault.current = false;
    setLoaded(false);
    api
      .layout()
      .then((rows) => {
        if (!alive) return;
        const hit = (rows as SavedStrip[]).find((s) => s.device_id === lampId);
        const layout = hit?.layout;
        if (layout?.corners?.length) {
          skipDefault.current = true;
          userAdjusted.current = true;
          setShape(asShape(layout.shape, "ring"));
          setStart(asCorner(layout.start_corner, "tl"));
          setClockwise(layout.clockwise !== false);
          setGapLeds(layout.gap_leds || 0);
          const nextShape = asShape(layout.shape, "ring");
          const nextStart = asCorner(layout.start_corner, "tl");
          const nextCw = layout.clockwise !== false;
          const nextNames = orderedCorners(nextStart, nextCw, nextShape);
          const fromCorners = nextNames.map((name, i) => {
            const found = layout.corners.find((c) => c.corner === name);
            return found?.led_index ?? layout.corners[i]?.led_index ?? 0;
          });
          const fromCount = hit?.led_count || leds;
          const toCount = leds || fromCount;
          setCornerLeds(
            toCount
              ? scaleCornerLeds(fromCorners, fromCount, toCount, isClosedShape(nextShape))
              : fromCorners,
          );
          setActiveCorner(0);
        }
        setLoaded(true);
      })
      .catch(() => {
        if (alive) setLoaded(true);
      });
    return () => {
      alive = false;
    };
  }, [lampId, freshLayout, live]);

  useEffect(() => {
    if (!freshLayout || !seedLayout?.corners?.length || userAdjusted.current) return;
    skipDefault.current = true;
    userAdjusted.current = true;
    seededFromLayout.current = true;
    const nextShape = asShape(seedLayout.shape, "ring");
    const nextStart = asCorner(seedLayout.start_corner, "bl");
    const nextCw = seedLayout.clockwise !== false;
    setShape(nextShape);
    setStart(nextStart);
    setClockwise(nextCw);
    setGapLeds(seedLayout.gap_leds || 0);
    const nextNames = orderedCorners(nextStart, nextCw, nextShape);
    const seeded = nextNames.map((name, i) => seedLayout.corners.find((c) => c.corner === name)?.led_index ?? seedLayout.corners[i]?.led_index ?? 0);
    setCornerLeds(leds ? sanitizeCornerLeds(seeded, leds, isClosedShape(nextShape)) : seeded);
    setLoaded(true);
  }, [freshLayout, seedLayout, leds]);

  const resetCorners = (nextShape: Shape, nextStart: Corner, nextCw: boolean) => {
    if (!leds || !laid[0]) return;
    userAdjusted.current = false;
    setCornerLeds(defaultCornerLeds(leds, nextShape, laid[0], nextStart, nextCw));
    setActiveCorner(0);
  };

  useEffect(() => {
    if (!loaded || !leds || !laid[0] || primed.current) return;
    primed.current = true;
    if (skipDefault.current) {
      skipDefault.current = false;
      return;
    }
    resetCorners(shape, start, clockwise);
  }, [loaded, leds]);

  useEffect(() => {
    if (!freshLayout || !leds || !laid[0] || userAdjusted.current || seededFromLayout.current) return;
    if (seedLayout?.corners?.length) return;
    resetCorners(shape, start, clockwise);
  }, [freshLayout, leds, shape, start, clockwise, laidKey, seedLayout]);

  useEffect(() => {
    if (!leds || !loaded) return;
    setCornerLeds((prev) => {
      if (!prev.length) return prev;
      const next = sanitizeCornerLeds(prev, leds, closed);
      return next.every((v, i) => v === prev[i]) && next.length === prev.length ? prev : next;
    });
  }, [leds, closed, loaded]);

  useEffect(() => {
    setSegments([{ color: COLORS[0], points: shapePoints(shape, laid, start, clockwise) }]);
  }, [shape, laid, start, clockwise]);

  useEffect(() => {
    if (!loaded) return;
    const layout = buildLayout(shape, start, clockwise, leds || 1, laid, cornerLeds, gapLeds);
    onLayout?.(layout);
    if (!lampId || !leds || variant === "shape" || !live) return;
    const timer = window.setTimeout(() => {
      api
        .layout()
        .then((rows) => {
          const prev = (rows as SavedStrip[]).filter((s) => s.device_id && s.device_id !== lampId);
          return api.saveLayout([
            ...prev,
            { device_id: lampId, led_count: leds, layout, segments: [] },
          ]);
        })
        .catch(() => undefined);
    }, 180);
    return () => window.clearTimeout(timer);
  }, [shape, start, clockwise, leds, cornerLeds, gapLeds, onLayout, lampId, loaded, variant, live, monitors.map((m) => m.id).join("|")]);

  useEffect(() => {
    if (!running) return;
    let raf = 0;
    let last = performance.now();
    const tick = (now: number) => {
      if (document.hidden) {
        last = now;
        raf = requestAnimationFrame(tick);
        return;
      }
      const dt = Math.min(48, now - last);
      last = now;
      setChase((v) => (v + dt / 1800) % 1);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);
    return () => cancelAnimationFrame(raf);
  }, [running]);

  const pts = segments[0]?.points ?? [];
  const chaseLed = leds ? ledNumberAt(chase, leds) : 0;
  const chasePt = useMemo(
    () => pointOnMappedPath(pts, cornerLeds, Math.max(0, chaseLed - 1), leds || 1, closed),
    [pts, cornerLeds, chaseLed, leds, closed],
  );
  const edgeCounts = edgeLedCounts(cornerLeds, leds || 1, closed);
  const labels = edgeLabels(names, closed);
  const pinLed = cornerLeds[activeCorner] ?? 0;
  const pinPt = useMemo(
    () => pointOnMappedPath(pts, cornerLeds, pinLed, leds || 1, closed),
    [pts, cornerLeds, pinLed, leds, closed],
  );
  const lastLocked = !closed ? names.length - 1 : -1;

  useEffect(() => {
    if (!lampId || !leds || !powerOn || !live) {
      if (lampId && !preview && !wizardHold) api.preview({ id: lampId, on: false }).catch(() => undefined);
      return;
    }
    const drive = preview || running || variant === "corners";
    if (!drive) {
      if (!preview && !wizardHold) api.preview({ id: lampId, on: false }).catch(() => undefined);
      return;
    }
    const send = () => {
      const cornerMode = variant === "corners" || variant === "strips";
      api
        .preview({
          id: lampId,
          on: true,
          mode: runningRef.current ? "layout" : cornerMode ? "corner" : "layout",
          count: leds,
          pin: pinLed / Math.max(1, leds - 1),
          chase: chaseRef.current,
          chase_on: runningRef.current,
          wrap: closed,
        })
        .catch(() => undefined);
    };
    send();
    const timer = window.setInterval(send, 40);
    return () => {
      window.clearInterval(timer);
      api.preview({ id: lampId, on: false }).catch(() => undefined);
    };
  }, [lampId, leds, preview, running, pinLed, shape, variant, wizardHold, powerOn, closed, live]);

  const shapes: { id: Shape; label: string }[] = [
    { id: "ring", label: t.shapeRing },
    { id: "u", label: t.shapeU },
    { id: "edge", label: t.shapeEdge },
    { id: "l", label: t.shapeL },
    { id: "bridge", label: t.shapeBridge },
    { id: "desk", label: t.shapeDesk },
  ];

  const nudge = (delta: number) => {
    if (!leds) return;
    userAdjusted.current = true;
    setCornerLeds((prev) => {
      const next = [...prev];
      const i = activeCorner;
      if (i === lastLocked) return prev;
      next[i] = clampCornerLed(next, i, (next[i] ?? 0) + delta, leds, closed);
      return next;
    });
  };

  return (
    <div className="canvas-wrap">
      <div className="canvas-edit-head">
        <div>
          <strong>{t.editingLamp}: {lampName || t.noDevice}</strong>
          {lampId && <div className="inline-engine copyable">{lampId}</div>}
        </div>
        {variant === "strips" && (
          <div className="canvas-menu">
            <button className="tiny" aria-label={t.lampMenu} onClick={() => setMenuOpen((v) => !v)}>
              <MoreHorizontal size={16} />
            </button>
            {menuOpen && (
              <div className="canvas-menu-pop glass-panel">
                <button className="tiny" onClick={() => { setMenuOpen(false); onSetup?.(); }}>{t.setupStrip}</button>
                <button className="tiny" onClick={() => { setMenuOpen(false); onRename?.(); }}>{t.renameLamp}</button>
                {canUpgrade && (
                  <button className="tiny" onClick={() => { setMenuOpen(false); onOta?.(); }}>{t.upgrade}</button>
                )}
                <button className="tiny" onClick={() => { setMenuOpen(false); onRemove?.(); }}>{t.removeLamp}</button>
              </div>
            )}
          </div>
        )}
      </div>
      {(variant === "shape" || variant === "strips") && (
        <>
        <div className="wizard-bar">
          {shapes.map((item) => (
            <button
              key={item.id}
              className={`tiny${shape === item.id ? " active" : ""}`}
              onClick={() => {
                setShape(item.id);
                resetCorners(item.id, start, clockwise);
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
        <div className="wizard-bar">
          <button className={`tiny${clockwise ? " active" : ""}`} onClick={() => { setClockwise(true); resetCorners(shape, start, true); }}>
            {t.clockwise}
          </button>
          <button className={`tiny${!clockwise ? " active" : ""}`} onClick={() => { setClockwise(false); resetCorners(shape, start, false); }}>
            {t.counterclockwise}
          </button>
        </div>
        </>
      )}
      {(variant === "shape" || variant === "corners" || variant === "strips") && (
        <div className="corner-pick">
          {(["tl", "tr", "bl", "br"] as Corner[]).map((corner) => (
            <button
              key={corner}
              type="button"
              className={`tiny${start === corner ? " active" : ""}`}
              onClick={() => {
                setStart(corner);
                resetCorners(shape, corner, clockwise);
              }}
            >
              {t[`corner_${corner}` as keyof typeof t] || corner}
            </button>
          ))}
        </div>
      )}
      <div
        className="canvas"
        ref={wrap}
        onClick={(e) => {
          const box = wrap.current?.getBoundingClientRect();
          if (!box) return;
          const p = { x: e.clientX - box.left, y: e.clientY - box.top };
          for (const m of laid) {
            const corner = nearCorner(m, p);
            if (corner) {
              if (variant === "shape") {
                setStart(corner);
                resetCorners(shape, corner, clockwise);
              }
              const idx = names.indexOf(corner);
              if (idx >= 0) setActiveCorner(idx);
              else {
                setStart(corner);
                resetCorners(shape, corner, clockwise);
              }
              break;
            }
            if (p.x >= m.x && p.x <= m.x + m.w && p.y >= m.y && p.y <= m.y + m.h) {
              onPickMonitor?.(m.id);
            }
          }
        }}
      >
        {laid.map((m, i) => (
          <article
            key={m.id}
            className="monitor-card"
            style={{ left: m.x, top: m.y, width: m.w, height: m.h }}
          >
            <div className="monitor-label">
              {i + 1} {m.aspectLabel || aspectLabel(m.logicalW || m.w, m.logicalH || m.h)}
              {m.resolution ? ` · ${m.resolution}` : ""}
            </div>
            <div className="monitor-screen" />
            {scanMargins && (
              <ScanBands
                box={m}
                margins={scanMargins[m.id] || DEFAULT_MARGINS}
                highlight={highlightSide}
              />
            )}
            {(["tl", "tr", "br", "bl"] as Corner[]).map((c) => {
              const box = inset(m, 14);
              const x = c === "tl" || c === "bl" ? box.x - m.x : box.x + box.w - m.x;
              const y = c === "tl" || c === "tr" ? box.y - m.y : box.y + box.h - m.y;
              const idx = names.indexOf(c);
              return (
                <span
                  key={c}
                  className={`corner-dot${start === c || idx === activeCorner ? " on" : ""}${start === c ? " start" : ""}`}
                  style={{ left: x, top: y }}
                >
                  {start === c ? t.startLed : ""}
                </span>
              );
            })}
          </article>
        ))}
        <svg className="overlay" viewBox={`0 0 ${size.w} ${size.h}`} preserveAspectRatio="none">
          {segments.map((seg, idx) => (
            <g key={idx}>
              <path
                d={seg.points.map((pt, i) => `${i === 0 ? "M" : "L"} ${pt.x} ${pt.y}`).join(" ")}
                stroke={seg.color}
                strokeWidth={10}
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
                opacity={0.22}
              />
              <path
                d={seg.points.map((pt, i) => `${i === 0 ? "M" : "L"} ${pt.x} ${pt.y}`).join(" ")}
                stroke={seg.color}
                strokeWidth={4}
                strokeLinecap="round"
                strokeLinejoin="round"
                fill="none"
              />
            </g>
          ))}
          <circle className="pin-dot" cx={pinPt.x} cy={pinPt.y} r={7} />
          {running && <circle className="chase-orb" cx={chasePt.x} cy={chasePt.y} r={8} />}
        </svg>
      </div>
      <div className="canvas-under">
      {(variant === "corners" || variant === "strips") && (
        <div className="pin-glass glass-panel">
          <span>
            {t.corner} {activeCorner + 1}/{Math.max(1, names.length)}: {CORNER_LABEL[names[activeCorner] || "tl"]}
          </span>
          <GlassSlider
            min={0}
            max={Math.max(1, leds - 1)}
            value={pinLed}
            ariaLabel={t.corner}
            format={(v) => `LED #${v + 1}`}
            onChange={(v) => {
              userAdjusted.current = true;
              setCornerLeds((prev) => {
                const next = [...prev];
                const i = activeCorner;
                if (i === lastLocked) return prev;
                next[i] = clampCornerLed(next, i, v, leds, closed);
                return next;
              });
            }}
          />
          <div className="nudge-row">
            <button className="tiny" onClick={() => nudge(-10)}>-10</button>
            <button className="tiny" onClick={() => nudge(-1)}>-1</button>
            <button className="tiny" onClick={() => nudge(1)}>+1</button>
            <button className="tiny" onClick={() => nudge(10)}>+10</button>
            <button
              className="tiny"
              onClick={() => setActiveCorner((v) => (v + 1) % Math.max(1, names.length))}
            >
              {t.nextCorner}
            </button>
          </div>
          <span className="pin-led">
            {leds
              ? `${labels.map((n, i) => `${n}: ${edgeCounts[i] ?? 0}`).join(" · ")} · ${edgeCounts.reduce((a, b) => a + b, 0)}/${leds}`
              : t.ledUnset}
          </span>
        </div>
      )}
      {(variant === "corners" || variant === "strips") && (
        <div className="wizard-bar">
          <button className="tiny" onClick={() => setRunning((v) => !v)}>
            {running ? <Pause size={14} /> : <Play size={14} />} {running ? t.stopChase : t.chase}
          </button>
          {running && leds ? <span className="pin-led">LED #{chaseLed} / {leds}</span> : null}
          {shape === "bridge" && (
            <label className="wizard-manual">
              {t.gapLeds}
              <input
                type="number"
                min={0}
                max={40}
                value={gapLeds}
                onChange={(e) => setGapLeds(Math.max(0, Number(e.target.value) || 0))}
              />
            </label>
          )}
        </div>
      )}
      </div>
    </div>
  );
}

function ScanBands({
  box,
  margins,
  highlight,
}: {
  box: { x: number; y: number; w: number; h: number };
  margins: ScanMargins;
  highlight?: string;
}) {
  const mgn = clampMargins(margins);
  const sides = [
    { id: "top", x: 0, y: (mgn.top.offset_pct / 100) * box.h, w: box.w, h: (mgn.top.depth_pct / 100) * box.h },
    {
      id: "bottom",
      x: 0,
      y: box.h - ((mgn.bottom.offset_pct + mgn.bottom.depth_pct) / 100) * box.h,
      w: box.w,
      h: (mgn.bottom.depth_pct / 100) * box.h,
    },
    { id: "left", x: (mgn.left.offset_pct / 100) * box.w, y: 0, w: (mgn.left.depth_pct / 100) * box.w, h: box.h },
    {
      id: "right",
      x: box.w - ((mgn.right.offset_pct + mgn.right.depth_pct) / 100) * box.w,
      y: 0,
      w: (mgn.right.depth_pct / 100) * box.w,
      h: box.h,
    },
  ];
  return (
    <svg className="scan-bands" viewBox={`0 0 ${box.w} ${box.h}`} preserveAspectRatio="none">
      {sides.map((s) => (
        <rect
          key={s.id}
          x={s.x}
          y={s.y}
          width={Math.max(1, s.w)}
          height={Math.max(1, s.h)}
          fill={!highlight || highlight === "all" || highlight === s.id ? "rgba(255,176,92,0.28)" : "rgba(255,176,92,0.10)"}
          stroke="#ffb05c"
          strokeWidth={!highlight || highlight === "all" || highlight === s.id ? 2 : 1}
        />
      ))}
    </svg>
  );
}
