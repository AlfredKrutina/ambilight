import { useCallback, useRef, type CSSProperties, type KeyboardEvent, type PointerEvent } from "react";

function clamp(n: number, min: number, max: number) {
  return Math.min(max, Math.max(min, n));
}

function snapValue(raw: number, snaps: number[] | undefined, magnet: number) {
  if (!snaps?.length) return raw;
  let best = raw;
  let dist = magnet;
  for (const s of snaps) {
    const d = Math.abs(raw - s);
    if (d <= dist) {
      dist = d;
      best = s;
    }
  }
  return best;
}

export function GlassSlider({
  min,
  max,
  value,
  onChange,
  onDragStart,
  onDragEnd,
  snaps,
  magnet,
  step = 1,
  disabled,
  ariaLabel,
  format,
  compact,
}: {
  min: number;
  max: number;
  value: number;
  onChange: (v: number) => void;
  onDragStart?: () => void;
  onDragEnd?: (v: number) => void;
  snaps?: number[];
  magnet?: number;
  step?: number;
  disabled?: boolean;
  ariaLabel: string;
  format?: (v: number) => string;
  compact?: boolean;
}) {
  const track = useRef<HTMLDivElement>(null);
  const span = Math.max(0.0001, max - min);
  const p = clamp((value - min) / span, 0, 1);
  const magnetDist = magnet ?? span * 0.035;

  const valueFromClientX = useCallback(
    (clientX: number) => {
      const el = track.current;
      if (!el) return value;
      const r = el.getBoundingClientRect();
      if (clientX <= r.left) return min;
      if (clientX >= r.right) return max;
      const ratio = clamp((clientX - r.left) / Math.max(1, r.width), 0, 1);
      const raw = min + ratio * span;
      const stepped = Math.round(raw / step) * step;
      return clamp(stepped, min, max);
    },
    [magnetDist, max, min, snaps, span, step, value],
  );

  const setFromPointer = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled) return;
    onChange(valueFromClientX(e.clientX));
  };

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    let next = value;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") next = value + step;
    else if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = value - step;
    else if (e.key === "Home") next = min;
    else if (e.key === "End") next = max;
    else if (e.key === "PageUp") next = value + step * 10;
    else if (e.key === "PageDown") next = value - step * 10;
    else return;
    e.preventDefault();
    onChange(clamp(snapValue(next, snaps, magnetDist), min, max));
  };

  return (
    <div
      className={`glass-slider${compact ? " compact" : ""}${disabled ? " disabled" : ""}`}
      style={{ "--p": p } as CSSProperties}
    >
      <div
        ref={track}
        className="glass-slider-track"
        role="slider"
        tabIndex={disabled ? -1 : 0}
        aria-label={ariaLabel}
        aria-valuemin={min}
        aria-valuemax={max}
        aria-valuenow={Math.round(value)}
        aria-valuetext={format ? format(value) : String(Math.round(value))}
        aria-disabled={disabled || undefined}
        onKeyDown={onKey}
        onPointerDown={(e) => {
          if (disabled || e.button !== 0) return;
          e.preventDefault();
          e.currentTarget.setPointerCapture(e.pointerId);
          onDragStart?.();
          setFromPointer(e);
        }}
        onPointerMove={(e) => {
          if (disabled || (e.buttons & 1) !== 1) return;
          if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
          setFromPointer(e);
        }}
        onPointerUp={(e) => {
          if (disabled) return;
          const v = valueFromClientX(e.clientX);
          onChange(v);
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            e.currentTarget.releasePointerCapture(e.pointerId);
          }
          onDragEnd?.(v);
        }}
        onPointerCancel={(e) => {
          if (e.currentTarget.hasPointerCapture(e.pointerId)) {
            e.currentTarget.releasePointerCapture(e.pointerId);
          }
          onDragEnd?.(value);
        }}
      >
        <div className="glass-slider-fill" />
        <div className="glass-slider-thumb-rail">
          <div className="glass-slider-thumb" />
        </div>
      </div>
      {format && <span className="glass-slider-value">{format(value)}</span>}
    </div>
  );
}
