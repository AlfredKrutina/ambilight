import { useEffect, useRef, useState } from "react";
import { api, DEFAULT_MARGINS, type ScanMargins } from "./api";
import { LightScrubber } from "./controls/LightScrubber";
import { clampMargins } from "./controls/headless";
import { copy, type Lang } from "./i18n";

type Side = "top" | "right" | "bottom" | "left";

export function ScanAreaCard({
  lang,
  monitors,
  selectedId,
  onSelect,
  overlayOn,
  ledZones,
  onOverlay,
  onLedZones,
  onHighlight,
  onMargins,
}: {
  lang: Lang;
  monitors: { id: string; logicalW?: number; logicalH?: number; logicalX?: number; logicalY?: number }[];
  selectedId: string;
  onSelect: (id: string) => void;
  overlayOn: boolean;
  ledZones: boolean;
  onOverlay: (on: boolean) => void;
  onLedZones: (on: boolean) => void;
  onHighlight: (side: Side | "all" | "") => void;
  onMargins: (id: string, margins: ScanMargins) => void;
}) {
  const t = copy[lang];
  const [all, setAll] = useState<Record<string, ScanMargins>>({});
  const [side, setSide] = useState<Side>("top");
  const mon = monitors.find((m) => m.id === selectedId) || monitors[0];
  const current = clampMargins((mon && all[mon.id]) || DEFAULT_MARGINS);
  const sides: { id: Side; label: string }[] = [
    { id: "top", label: t.scanTop },
    { id: "right", label: t.scanRight },
    { id: "bottom", label: t.scanBottom },
    { id: "left", label: t.scanLeft },
  ];
  const pending = useRef<{ id: string; margins: ScanMargins } | null>(null);
  const raf = useRef(0);
  const seq = useRef(0);

  useEffect(() => {
    api
      .scanMargins()
      .then((r) => {
        const next: Record<string, ScanMargins> = {};
        for (const m of monitors) {
          next[m.id] = clampMargins(r.margins?.[m.id] || r.monitors?.[m.id]?.margins || DEFAULT_MARGINS);
        }
        setAll(next);
        if (mon) onMargins(mon.id, next[mon.id] || DEFAULT_MARGINS);
      })
      .catch(() => undefined);
  }, [monitors.map((m) => m.id).join("|")]);

  const flush = () => {
    raf.current = 0;
    const job = pending.current;
    if (!job) return;
    pending.current = null;
    const my = ++seq.current;
    api
      .saveScanMargins(job.id, job.margins)
      .then((r) => {
        if (my !== seq.current || pending.current || !r.margins) return;
        const clamped = clampMargins(r.margins);
        setAll((prev) => ({ ...prev, [job.id]: clamped }));
        onMargins(job.id, clamped);
      })
      .catch(() => undefined);
  };

  const persist = (id: string, next: ScanMargins) => {
    const clamped = clampMargins(next);
    setAll((prev) => ({ ...prev, [id]: clamped }));
    onMargins(id, clamped);
    pending.current = { id, margins: clamped };
    if (!raf.current) raf.current = window.requestAnimationFrame(flush);
  };

  useEffect(() => {
    return () => {
      if (raf.current) window.cancelAnimationFrame(raf.current);
    };
  }, []);

  return (
    <section className="scan-card glass-panel edge-host">
      <div className="scan-head">
        <select
          value={selectedId || mon?.id || ""}
          onChange={(e) => onSelect(e.target.value)}
          aria-label={t.scanMonitor}
        >
          {monitors.map((m, i) => (
            <option key={m.id} value={m.id}>{i + 1}</option>
          ))}
        </select>
        <div className="scan-sides">
          {sides.map((s) => (
            <button
              key={s.id}
              type="button"
              className={`tiny scan-side${side === s.id ? " active" : ""}`}
              onClick={() => {
                setSide(s.id);
                onHighlight(s.id);
              }}
            >
              {s.label}
            </button>
          ))}
        </div>
        <button
          type="button"
          className="tiny"
          onClick={() => {
            if (!mon) return;
            api.resetScanMargins(mon.id).then(() => persist(mon.id, { ...DEFAULT_MARGINS })).catch(() => undefined);
          }}
        >
          Reset
        </button>
      </div>
      <div className="scan-sliders">
        <label>
          {t.scanOffset}
          <LightScrubber
            compact
            value={current[side].offset_pct}
            min={0}
            max={45}
            snaps={[]}
            magnet={0}
            wheelStep={1}
            format={(v) => `${v.toFixed(1)}%`}
            ariaLabel={t.scanOffset}
            onChange={(v) => {
              if (!mon) return;
              persist(mon.id, { ...current, [side]: { ...current[side], offset_pct: v } });
            }}
          />
        </label>
        <label>
          {t.scanDepth}
          <LightScrubber
            compact
            value={current[side].depth_pct}
            min={1}
            max={40}
            snaps={[]}
            magnet={0}
            wheelStep={1}
            format={(v) => `${v.toFixed(1)}%`}
            ariaLabel={t.scanDepth}
            onChange={(v) => {
              if (!mon) return;
              persist(mon.id, { ...current, [side]: { ...current[side], depth_pct: v } });
            }}
          />
        </label>
      </div>
      <div className="scan-actions">
        <button type="button" className={`tiny${overlayOn ? " active" : ""}`} onClick={() => onOverlay(!overlayOn)}>
          {overlayOn ? t.scanOverlayOn : t.scanOverlay}
        </button>
        <button type="button" className={`tiny${ledZones ? " active" : ""}`} onClick={() => onLedZones(!ledZones)}>
          {t.scanLedZones}
        </button>
      </div>
    </section>
  );
}
