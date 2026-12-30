import { useMemo, useRef, useState } from "react";
import { Link, RotateCcw } from "lucide-react";
import { DEFAULT_MARGINS, type ScanMargins, type SideMargin } from "../api";
import { clampMargins } from "./headless";
import { LightScrubber } from "./LightScrubber";

type Side = "top" | "right" | "bottom" | "left";
type Mon = { id: string; logicalW?: number; logicalH?: number; logicalX?: number; logicalY?: number };

function layout(monitors: Mon[], w: number, h: number) {
  if (!monitors.length) return [];
  const minX = Math.min(...monitors.map((m) => m.logicalX ?? 0));
  const minY = Math.min(...monitors.map((m) => m.logicalY ?? 0));
  const maxX = Math.max(...monitors.map((m) => (m.logicalX ?? 0) + (m.logicalW || 1920)));
  const maxY = Math.max(...monitors.map((m) => (m.logicalY ?? 0) + (m.logicalH || 1080)));
  const spanX = Math.max(1, maxX - minX);
  const spanY = Math.max(1, maxY - minY);
  const scale = Math.min((w - 24) / spanX, (h - 24) / spanY);
  return monitors.map((m) => ({
    id: m.id,
    x: 12 + ((m.logicalX ?? 0) - minX) * scale,
    y: 12 + ((m.logicalY ?? 0) - minY) * scale,
    w: (m.logicalW || 1920) * scale,
    h: (m.logicalH || 1080) * scale,
    pw: m.logicalW || 1920,
    ph: m.logicalH || 1080,
  }));
}

function sideDim(side: Side, mon?: { pw: number; ph: number }) {
  return side === "left" || side === "right" ? mon?.pw || 1920 : mon?.ph || 1080;
}

export function DirectEdgeCanvas({
  monitors,
  selectedId,
  margins,
  onSelect,
  onMargins,
  onHighlight,
  onReset,
}: {
  monitors: Mon[];
  selectedId: string;
  margins: Record<string, ScanMargins>;
  onSelect: (id: string) => void;
  onMargins: (id: string, next: ScanMargins) => void;
  onHighlight: (side: Side | "all" | "") => void;
  onReset: () => void;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const drag = useRef<{ side: Side; kind: "offset" | "depth"; startPct: number; startVal: number } | null>(null);
  const [size, setSize] = useState({ w: 800, h: 480 });
  const [link, setLink] = useState(false);
  const [side, setSide] = useState<Side>("top");
  const [unit, setUnit] = useState<"px" | "%">("%");
  const laid = useMemo(() => layout(monitors, size.w, size.h), [monitors, size]);
  const mon = laid.find((m) => m.id === selectedId) || laid[0];
  const currentMargins = clampMargins((mon && margins[mon.id]) || DEFAULT_MARGINS);
  const current = currentMargins[link ? "top" : side];
  const dimPx = sideDim(side, mon);

  const persistMargins = (id: string, next: ScanMargins) => {
    onMargins(id, clampMargins(next));
  };

  const persistSide = (nextSide: SideMargin) => {
    if (!mon) return;
    const next = link
      ? { top: nextSide, right: nextSide, bottom: nextSide, left: nextSide }
      : { ...currentMargins, [side]: nextSide };
    persistMargins(mon.id, next);
  };

  const formatOffset = (v: number) =>
    unit === "px" ? `${Math.round((v / 100) * dimPx)} px` : `${v.toFixed(1)}%`;
  const formatDepth = (v: number) =>
    unit === "px" ? `${Math.round((v / 100) * dimPx)} px` : `${v.toFixed(1)}%`;

  return (
    <div className="edge-canvas-wrap">
      <div
        ref={wrap}
        className="edge-canvas"
        onPointerDown={() => {
          const el = wrap.current;
          if (el) setSize({ w: el.clientWidth, h: el.clientHeight });
        }}
      >
        {laid.map((m) => {
          const mg = clampMargins(margins[m.id] || DEFAULT_MARGINS);
          return (
            <div
              key={m.id}
              className={`edge-mon${m.id === mon?.id ? " active" : ""}`}
              style={{ left: m.x, top: m.y, width: m.w, height: m.h }}
              onClick={() => onSelect(m.id)}
            >
              {(["top", "right", "bottom", "left"] as Side[]).map((s) => {
                const horiz = s === "left" || s === "right";
                const dim = horiz ? m.w : m.h;
                const realDim = horiz ? m.pw : m.ph;
                const off = (mg[s].offset_pct / 100) * dim;
                const dep = (mg[s].depth_pct / 100) * dim;
                const active = (!link && side === s) || link;
                const tip = `Offset ${mg[s].offset_pct.toFixed(1)}% · ${Math.round((mg[s].offset_pct / 100) * realDim)} px · Depth ${mg[s].depth_pct.toFixed(1)}% · ${Math.round((mg[s].depth_pct / 100) * realDim)} px`;
                return (
                  <i
                    key={s}
                    className={`edge-band ${s}${active ? " hot" : ""}`}
                    title={tip}
                    style={
                      s === "top"
                        ? { top: off, height: dep }
                        : s === "bottom"
                          ? { bottom: off, height: dep }
                          : s === "left"
                            ? { left: off, width: dep }
                            : { right: off, width: dep }
                    }
                    onPointerDown={(e) => {
                      e.stopPropagation();
                      setSide(s);
                      onHighlight(s);
                      (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
                      const rect = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
                      const local =
                        s === "left" || s === "right" ? e.clientX - rect.left : e.clientY - rect.top;
                      const dimPxNow = s === "left" || s === "right" ? rect.width : rect.height;
                      const fromOuter = s === "right" || s === "bottom" ? dimPxNow - local : local;
                      const pct = (fromOuter / Math.max(1, dimPxNow)) * 100;
                      const cur = mg[s];
                      const distOff = Math.abs(fromOuter - (cur.offset_pct / 100) * dimPxNow);
                      const inner = ((cur.offset_pct + cur.depth_pct) / 100) * dimPxNow;
                      const distIn = Math.abs(fromOuter - inner);
                      drag.current = {
                        side: s,
                        kind: distOff <= distIn ? "offset" : "depth",
                        startPct: pct,
                        startVal: distOff <= distIn ? cur.offset_pct : cur.depth_pct,
                      };
                    }}
                    onPointerMove={(e) => {
                      if (!(e.currentTarget as HTMLElement).hasPointerCapture(e.pointerId) || !drag.current) return;
                      const rect = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
                      const local =
                        s === "left" || s === "right" ? e.clientX - rect.left : e.clientY - rect.top;
                      const dimPxNow = s === "left" || s === "right" ? rect.width : rect.height;
                      const fromOuter = s === "right" || s === "bottom" ? dimPxNow - local : local;
                      const pct = (fromOuter / Math.max(1, dimPxNow)) * 100;
                      const cur = mg[s];
                      const fine = e.altKey ? 0.1 : 1;
                      const nextVal = e.altKey
                        ? drag.current.startVal + (pct - drag.current.startPct) * fine
                        : pct;
                      const nextSide =
                        drag.current.kind === "offset"
                          ? { ...cur, offset_pct: nextVal }
                          : { ...cur, depth_pct: nextVal - (e.altKey ? 0 : cur.offset_pct) };
                      if (drag.current.kind === "depth" && e.altKey) {
                        nextSide.depth_pct = nextVal;
                      }
                      const base = clampMargins(margins[m.id] || DEFAULT_MARGINS);
                      const next = link
                        ? { top: nextSide, right: nextSide, bottom: nextSide, left: nextSide }
                        : { ...base, [s]: nextSide };
                      persistMargins(m.id, next);
                    }}
                    onPointerUp={() => {
                      drag.current = null;
                    }}
                  />
                );
              })}
            </div>
          );
        })}
      </div>
      <div className="edge-bar">
        <button type="button" className={`icon-btn${link ? " active" : ""}`} aria-label="Link" onClick={() => { setLink((v) => !v); onHighlight(link ? side : "all"); }}>
          <Link size={18} />
        </button>
        <button type="button" className="icon-btn" aria-label="Reset" onClick={onReset}>
          <RotateCcw size={18} />
        </button>
        <button type="button" className="icon-btn" aria-label="Units" onClick={() => setUnit((u) => (u === "px" ? "%" : "px"))}>
          {unit}
        </button>
        <LightScrubber
          value={current.offset_pct}
          min={0}
          max={45}
          snaps={[]}
          magnet={0}
          wheelStep={1}
          format={formatOffset}
          ariaLabel="Offset"
          onChange={(v) => persistSide({ ...current, offset_pct: v })}
        />
        <LightScrubber
          value={current.depth_pct}
          min={1}
          max={40}
          snaps={[]}
          magnet={0}
          wheelStep={1}
          format={formatDepth}
          ariaLabel="Depth"
          onChange={(v) => persistSide({ ...current, depth_pct: v })}
        />
      </div>
    </div>
  );
}
