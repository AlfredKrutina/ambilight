import { useState, type KeyboardEvent, type PointerEvent, type WheelEvent } from "react";
import { clamp, stepDial } from "./headless";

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
  const [edit, setEdit] = useState(false);
  const [draft, setDraft] = useState(String(value));
  const lastX = useState({ x: 0 })[0];

  return (
    <div
      className="step-dial"
      role="slider"
      tabIndex={0}
      aria-label={ariaLabel}
      aria-valuemin={min}
      aria-valuemax={max}
      aria-valuenow={value}
      onPointerDown={(e: PointerEvent<HTMLDivElement>) => {
        e.currentTarget.setPointerCapture(e.pointerId);
        lastX.x = e.clientX;
      }}
      onPointerMove={(e: PointerEvent<HTMLDivElement>) => {
        if (!e.currentTarget.hasPointerCapture(e.pointerId)) return;
        const dx = e.clientX - lastX.x;
        if (Math.abs(dx) < 8) return;
        lastX.x = e.clientX;
        onChange(stepDial(value, dx > 0 ? 1 : -1, e.shiftKey, min, max));
      }}
      onWheel={(e: WheelEvent<HTMLDivElement>) => {
        e.preventDefault();
        onChange(stepDial(value, e.deltaY < 0 ? 1 : -1, e.shiftKey, min, max));
      }}
      onKeyDown={(e: KeyboardEvent<HTMLDivElement>) => {
        if (e.key === "ArrowRight" || e.key === "ArrowUp") {
          e.preventDefault();
          onChange(stepDial(value, 1, e.shiftKey, min, max));
        } else if (e.key === "ArrowLeft" || e.key === "ArrowDown") {
          e.preventDefault();
          onChange(stepDial(value, -1, e.shiftKey, min, max));
        }
      }}
      onDoubleClick={() => {
        setDraft(String(value));
        setEdit(true);
      }}
    >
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
