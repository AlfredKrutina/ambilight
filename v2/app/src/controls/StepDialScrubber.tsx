import { useRef, useState, type KeyboardEvent, type PointerEvent } from "react";
import { clamp } from "./headless";

export function StepDialScrubber({
  value,
  min,
  max,
  onChange,
  ariaLabel,
}: {
  value: number;
  min: number;
  max: number;
  onChange: (v: number) => void;
  ariaLabel: string;
}) {
  const track = useRef<HTMLDivElement>(null);
  const [edit, setEdit] = useState(false);
  const [draft, setDraft] = useState(String(value));
  const fill = ((clamp(value, min, max) - min) / Math.max(1, max - min)) * 100;

  const valueFromClientX = (clientX: number) => {
    const el = track.current;
    if (!el) return value;
    const r = el.getBoundingClientRect();
    if (clientX <= r.left) return min;
    if (clientX >= r.right) return max;
    const ratio = Math.min(1, Math.max(0, (clientX - r.left) / Math.max(1, r.width)));
    return Math.round(min + ratio * (max - min));
  };

  const endDrag = (e: PointerEvent<HTMLDivElement>) => {
    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
      e.currentTarget.releasePointerCapture(e.pointerId);
    }
  };

  return (
    <div
      ref={track}
      className="step-dial led-slider"
      role="slider"
      tabIndex={0}
      aria-label={ariaLabel}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      onPointerDown={(e: PointerEvent<HTMLDivElement>) => {
        if (e.button !== 0 || edit) return;
        e.preventDefault();
        e.currentTarget.setPointerCapture(e.pointerId);
        onChange(valueFromClientX(e.clientX));
      }}
      onPointerMove={(e: PointerEvent<HTMLDivElement>) => {
        if ((e.buttons & 1) !== 1 || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
        onChange(valueFromClientX(e.clientX));
      }}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onKeyDown={(e: KeyboardEvent<HTMLDivElement>) => {
        if (e.key === "ArrowRight" || e.key === "ArrowUp") {
          e.preventDefault();
          onChange(clamp(value + 1, min, max));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
          e.preventDefault();
          onChange(clamp(value - 1, min, max));
        }
      }}
      onDoubleClick={() => {
        setDraft(String(value));
        setEdit(true);
      }}
    >
      <div className="light-scrubber-fill" style={{ width: `${fill}%` }} />
      {edit ? (
        <input
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => {
            const n = Number(draft);
            if (Number.isFinite(n)) onChange(clamp(Math.round(n), min, max));
            setEdit(false);
          }}
        />
      ) : (
        <>
          <strong>#{value}</strong>
          <span>/ {max}</span>
        </>
      )}
    </div>
  );
}
