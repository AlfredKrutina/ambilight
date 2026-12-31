import { useRef, type PointerEvent } from "react";
import { clamp, hsvToRgb } from "./headless";

const PALETTES: { name: string; rgb: [number, number, number] }[] = [
  { name: "Amber", rgb: [255, 176, 92] },
  { name: "Ember", rgb: [255, 92, 72] },
  { name: "Day", rgb: [255, 244, 220] },
  { name: "Ice", rgb: [120, 196, 255] },
];

export function ColorWarmthPad({
  hue,
  sat,
  kelvin,
  hueLabel,
  satLabel,
  kelvinLabel,
  onHsv,
  onKelvin,
  onCommitPalette,
}: {
  hue: number;
  sat: number;
  kelvin: number;
  hueLabel: string;
  satLabel: string;
  kelvinLabel: string;
  onHsv: (hue: number, sat: number, rgb: [number, number, number]) => void;
  onKelvin: (kelvin: number) => void;
  onPreview: (rgb: [number, number, number]) => void;
  onCommitPalette: (rgb: [number, number, number]) => void;
}) {
  const box = useRef<HTMLDivElement>(null);
  const fromPad = (e: PointerEvent<HTMLDivElement>) => {
    const el = box.current;
    if (!el) return;
    const r = el.getBoundingClientRect();
    const nx = clamp((e.clientX - r.left) / Math.max(1, r.width), 0, 1);
    const ny = clamp(1 - (e.clientY - r.top) / Math.max(1, r.height), 0, 1);
    const nextHue = nx * 360;
    const nextSat = ny;
    onHsv(nextHue, nextSat, hsvToRgb(nextHue, nextSat, 1));
  };
  const endDrag = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };
  const k = clamp(kelvin, 2700, 6500);
  return (
    <div className="warmth-wrap">
      <div
        ref={box}
        className="warmth-pad"
        role="slider"
        tabIndex={0}
        aria-label={`${hueLabel} ${satLabel}`}
        aria-valuetext={`${Math.round(hue)}° ${Math.round(sat * 100)}%`}
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          e.preventDefault();
          e.currentTarget.setPointerCapture(e.pointerId);
          fromPad(e);
        }}
        onPointerMove={(e) => {
          if ((e.buttons & 1) !== 1) return;
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          fromPad(e);
        }}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
        onLostPointerCapture={() => undefined}
      >
        <i style={{ left: `${(hue / 360) * 100}%`, top: `${(1 - sat) * 100}%` }} />
      </div>
      <label className="kelvin-strip">
        <span>{kelvinLabel}</span>
        <input
          type="range"
          min={2700}
          max={6500}
          step={50}
          value={k}
          aria-label={kelvinLabel}
          onChange={(e) => onKelvin(Number(e.target.value))}
        />
        <strong>{Math.round(k)} K</strong>
      </label>
      <div className="warmth-palettes">
        {PALETTES.map((p) => (
          <button
            key={p.name}
            type="button"
            className="swatch"
            aria-label={p.name}
            style={{ background: `rgb(${p.rgb.join(" ")})` }}
            onClick={() => onCommitPalette(p.rgb)}
          />
        ))}
      </div>
    </div>
  );
}
