import { useRef, useState, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import { clamp, wheelBrightness } from "./headless";

export function LightScrubber({
  value,
  onChange,
  onDragStart,
  onDragEnd,
  disabled,
  ariaLabel,
  min = 0,
  max = 100,
  format,
  wheelStep = 1,
  compact,
  hideValue,
}: {
  value: number;
  onChange: (v: number) => void;
  onDragStart?: () => void;
  onDragEnd?: (v: number) => void;
  disabled?: boolean;
  ariaLabel: string;
  min?: number;
  max?: number;
  format?: (v: number) => string;
  snaps?: number[];
  magnet?: number;
  wheelStep?: number;
  compact?: boolean;
  hideValue?: boolean;
}) {
  const track = useRef<HTMLDivElement>(null);
  const [edit, setEdit] = useState(false);
  const shown = format ? format(Math.round(value)) : `${Math.round(value)}%`;
  const [draft, setDraft] = useState(String(Math.round(value)));
  const fill = ((clamp(value, min, max) - min) / Math.max(0.001, max - min)) * 100;

  const valueFromClientX = (clientX: number) => {
    const el = track.current;
    if (!el) return Math.round(value);
    const r = el.getBoundingClientRect();
    if (clientX <= r.left) return min;
    if (clientX >= r.right) return max;
    const ratio = Math.min(1, Math.max(0, (clientX - r.left) / Math.max(1, r.width)));
    return Math.round(min + ratio * (max - min));
  };

  const commit = (n: number) => onChange(clamp(Math.round(n), min, max));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || e.button !== 0 || edit) return;
    e.preventDefault();
    e.currentTarget.setPointerCapture(e.pointerId);
    onDragStart?.();
    commit(valueFromClientX(e.clientX));
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || (e.buttons & 1) !== 1) return;
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    commit(valueFromClientX(e.clientX));
  };
  const endDrag = (e: PointerEvent<HTMLDivElement>) => {
    if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const next = valueFromClientX(e.clientX);
    commit(next);
    e.currentTarget.releasePointerCapture(e.pointerId);
    onDragEnd?.(next);
  };
  const onWheel = (e: WheelEvent<HTMLDivElement>) => {
    if (disabled) return;
    e.preventDefault();
    const step = e.altKey ? Math.max(1, wheelStep) : wheelStep;
    onChange(wheelBrightness(value, e.deltaY < 0 ? 1 : -1, min, max, step));
  };
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const step = e.shiftKey ? wheelStep * 5 : wheelStep;
    let next = value;
    if (e.key === "ArrowRight" || e.key === "ArrowUp") next = value + step;
    else if (e.key === "ArrowLeft" || e.key === "ArrowDown") next = value - step;
    else if (e.key === "Home") next = min;
    else if (e.key === "End") next = max;
    else return;
    e.preventDefault();
    commit(next);
  };

  return (
    <div
      ref={track}
      className={`light-scrubber${compact ? " compact" : ""}${disabled ? " disabled" : ""}`}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={ariaLabel}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Math.round(value)}
      aria-valuetext={shown}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={endDrag}
      onPointerCancel={endDrag}
      onWheel={onWheel}
      onKeyDown={onKey}
      onDoubleClick={() => {
        setDraft(String(Math.round(value)));
        setEdit(true);
      }}
    >
      <div className="light-scrubber-fill" style={{ width: `${fill}%` }} />
      {hideValue && !edit ? null : edit ? (
        <input
          className="light-scrubber-input"
          autoFocus
          value={draft}
          onChange={(e) => setDraft(e.target.value)}
          onBlur={() => {
            const n = Number(draft);
            if (Number.isFinite(n)) commit(n);
            setEdit(false);
          }}
          onKeyDown={(e) => {
            if (e.key === "Enter") (e.target as HTMLInputElement).blur();
          }}
        />
      ) : (
        <strong className="light-scrubber-value">{shown}</strong>
      )}
    </div>
  );
}
