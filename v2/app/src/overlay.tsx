import React, { useEffect, useMemo, useState } from "react";
import ReactDOM from "react-dom/client";
import { api, DEFAULT_MARGINS, type LedRect, type ScanMargins } from "./api";
import { clampMargins } from "./controls/headless";

type Side = "top" | "right" | "bottom" | "left";

type OverlayState = {
  monitorId: string;
  w: number;
  h: number;
  margins: ScanMargins;
  highlight?: Side | "all" | "";
  ledZones: boolean;
  lang: "en" | "cs";
};

const SIDE_LABEL: Record<"en" | "cs", Record<Side, string>> = {
  en: { top: "Top", right: "Right", bottom: "Bottom", left: "Left" },
  cs: { top: "Nahoře", right: "Vpravo", bottom: "Dole", left: "Vlevo" },
};

function band(side: Side, m: ScanMargins, w: number, h: number) {
  const s = clampMargins(m)[side];
  if (side === "top") {
    const y = (s.offset_pct / 100) * h;
    const d = Math.max(1, (s.depth_pct / 100) * h);
    return { x: 0, y, w, h: d };
  }
  if (side === "bottom") {
    const d = Math.max(1, (s.depth_pct / 100) * h);
    const y = h - (s.offset_pct / 100) * h - d;
    return { x: 0, y, w, h: d };
  }
  if (side === "left") {
    const x = (s.offset_pct / 100) * w;
    const d = Math.max(1, (s.depth_pct / 100) * w);
    return { x, y: 0, w: d, h };
  }
  const d = Math.max(1, (s.depth_pct / 100) * w);
  const x = w - (s.offset_pct / 100) * w - d;
  return { x, y: 0, w: d, h };
}

function OverlayApp() {
  const params = new URLSearchParams(window.location.search);
  const monitorId = params.get("monitor") || "";
  const [state, setState] = useState<OverlayState>({
    monitorId,
    w: window.innerWidth,
    h: window.innerHeight,
    margins: DEFAULT_MARGINS,
    highlight: "",
    ledZones: false,
    lang: "en",
  });
  const [rects, setRects] = useState<{ rect: LedRect; color: [number, number, number]; i: number }[]>([]);

  useEffect(() => {
    const onResize = () => setState((s) => ({ ...s, w: window.innerWidth, h: window.innerHeight }));
    window.addEventListener("resize", onResize);
    let unlisten: (() => void) | undefined;
    void import("@tauri-apps/api/event")
      .then(({ listen }) =>
        listen<OverlayState>("overlay-state", (e) => {
          if (!e.payload.monitorId || e.payload.monitorId === monitorId) {
            setState((prev) => ({ ...prev, ...e.payload, w: window.innerWidth, h: window.innerHeight }));
          }
        }).then((fn) => {
          unlisten = fn;
        }),
      )
      .catch(() => undefined);
    return () => {
      window.removeEventListener("resize", onResize);
      unlisten?.();
    };
  }, [monitorId]);

  useEffect(() => {
    if (!state.ledZones) {
      setRects([]);
      return;
    }
    let alive = true;
    const tick = () => {
      api
        .scanPreview()
        .then((r) => {
          if (!alive) return;
          const next: { rect: LedRect; color: [number, number, number]; i: number }[] = [];
          (r.lut?.leds || []).forEach((led, i) => {
            if (led.rect && led.rect.monitor_stable_id === monitorId) {
              next.push({ rect: led.rect, color: r.colors[i] || [255, 176, 92], i });
            }
          });
          setRects(next);
        })
        .catch(() => undefined);
    };
    tick();
    const id = window.setInterval(tick, 100);
    return () => {
      alive = false;
      window.clearInterval(id);
    };
  }, [monitorId, state.ledZones]);

  const sides: Side[] = ["top", "right", "bottom", "left"];
  const labels = SIDE_LABEL[state.lang] || SIDE_LABEL.en;
  const bands = useMemo(
    () => sides.map((side) => ({ side, box: band(side, state.margins, state.w, state.h) })),
    [state.margins, state.w, state.h],
  );

  return (
    <svg width="100%" height="100%" viewBox={`0 0 ${state.w} ${state.h}`} preserveAspectRatio="none">
      <defs>
        <pattern id="hatch" width="8" height="8" patternUnits="userSpaceOnUse">
          <path d="M0 8 L8 0" stroke="rgba(255,255,255,0.28)" strokeWidth="1" />
        </pattern>
      </defs>
      {bands.map(({ side, box }) => {
        const m = clampMargins(state.margins)[side];
        const active = !state.highlight || state.highlight === "all" || state.highlight === side;
        const skipped =
          side === "top"
            ? { x: 0, y: 0, w: state.w, h: box.y }
            : side === "bottom"
              ? { x: 0, y: box.y + box.h, w: state.w, h: Math.max(0, state.h - (box.y + box.h)) }
              : side === "left"
                ? { x: 0, y: 0, w: box.x, h: state.h }
                : { x: box.x + box.w, y: 0, w: Math.max(0, state.w - (box.x + box.w)), h: state.h };
        return (
          <g key={side} opacity={active ? 1 : 0.35}>
            {skipped.w > 0 && skipped.h > 0 && (
              <rect x={skipped.x} y={skipped.y} width={skipped.w} height={skipped.h} fill="url(#hatch)" />
            )}
            <rect
              x={box.x}
              y={box.y}
              width={box.w}
              height={box.h}
              fill="rgba(255,176,92,0.10)"
              stroke={active ? "#ffb05c" : "rgba(255,176,92,0.55)"}
              strokeWidth={active ? 3 : 2}
            />
            <text
              x={side === "right" ? box.x - 8 : box.x + 10}
              y={side === "bottom" ? box.y - 8 : box.y + 18}
              fill="#fff7ea"
              fontSize="14"
              fontFamily="Segoe UI, sans-serif"
              textAnchor={side === "right" ? "end" : "start"}
            >
              {`${labels[side]} · Offset ${Math.min(100, m.offset_pct).toFixed(0)}% · Depth ${Math.min(100, m.depth_pct).toFixed(0)}%`}
            </text>
          </g>
        );
      })}
      {state.ledZones &&
        rects.map(({ rect, color, i }) => (
          <g key={i}>
            <rect
              x={(rect.x / Math.max(1, state.w)) * state.w}
              y={(rect.y / Math.max(1, state.h)) * state.h}
              width={Math.max(1, rect.w)}
              height={Math.max(1, rect.h)}
              fill={`rgba(${color[0]},${color[1]},${color[2]},0.35)`}
              stroke="rgba(255,255,255,0.55)"
              strokeWidth="1"
            />
          </g>
        ))}
      {state.ledZones && rects[0] && (
        <text x={12} y={state.h - 16} fill="#fff7ea" fontSize="13">
          LED #{rects[0].i + 1}–#{rects[rects.length - 1].i + 1}
        </text>
      )}
    </svg>
  );
}

ReactDOM.createRoot(document.getElementById("root")!).render(
  <React.StrictMode>
    <OverlayApp />
  </React.StrictMode>,
);
