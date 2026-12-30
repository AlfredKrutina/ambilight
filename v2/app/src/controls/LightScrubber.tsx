import { useRef, useState, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import { applyLightScrub, clamp, wheelBrightness } from "./headless";

export function LightScrubber({
  value,
  onChange,
  disabled,
  ariaLabel,
  min = 0,
  max = 100,
  format,
  snaps,
  magnet = 1.5,
  wheelStep = 1,
  compact,
  hideValue,
}: {
  value: number;
  onChange: (v: number) => void;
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
  const lastX = useRef(0);
  const [edit, setEdit] = useState(false);
  const shown = format ? format(value) : `${Math.round(value)}%`;
  const [draft, setDraft] = useState(String(Math.round(value)));
  const fill = ((clamp(value, min, max) - min) / Math.max(0.001, max - min)) * 100;

  const commit = (n: number) => onChange(clamp(n, min, max));

  const onPointerDown = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled) return;
    e.currentTarget.setPointerCapture(e.pointerId);
    lastX.current = e.clientX;
  };
  const onPointerMove = (e: PointerEvent<HTMLDivElement>) => {
    if (disabled || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
    const dx = e.clientX - lastX.current;
    lastX.current = e.clientX;
    onChange(
      applyLightScrub(value, dx, {
        shift: e.shiftKey,
        alt: e.altKey,
        min,
        max,
        trackPx: e.currentTarget.clientWidth,
        snaps,
        magnet,
      }),
    );
  };
  const onWheel = (e: WheelEvent<HTMLDivElement>) => {
    if (disabled) return;
    e.preventDefault();
    const step = e.altKey ? Math.max(0.1, wheelStep * 0.1) : wheelStep;
    onChange(wheelBrightness(value, e.deltaY < 0 ? 1 : -1, min, max, step));
  };
  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    const step = e.altKey ? Math.max(0.1, wheelStep * 0.1) : e.shiftKey ? wheelStep * 1.5 : wheelStep;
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
      className={`light-scrubber${compact ? " compact" : ""}${disabled ? " disabled" : ""}`}
      role="slider"
      tabIndex={disabled ? -1 : 0}
      aria-label={ariaLabel}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={Math.round(value * 10) / 10}
      aria-valuetext={shown}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onWheel={onWheel}
      onKeyDown={onKey}
      onDoubleClick={() => {
        setDraft(String(Math.round(value * 10) / 10));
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
