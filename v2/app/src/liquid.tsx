import { useLayoutEffect, useState, type CSSProperties, type KeyboardEvent, type ReactNode } from "react";

type Option<T extends string> = { id: T; label: ReactNode; ariaLabel?: string };

export function LiquidSegmentedControl<T extends string>({
  options,
  value,
  onChange,
  compact,
  ariaLabel,
  className,
}: {
  options: Option<T>[];
  value: T;
  onChange: (id: T) => void;
  compact?: boolean;
  ariaLabel?: string;
  className?: string;
}) {
  const idx = Math.max(0, options.findIndex((o) => o.id === value));
  const n = Math.max(1, options.length);

  const onKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key !== "ArrowRight" && e.key !== "ArrowLeft" && e.key !== "Home" && e.key !== "End") return;
    e.preventDefault();
    if (e.key === "Home") onChange(options[0].id);
    else if (e.key === "End") onChange(options[options.length - 1].id);
    else {
      const dir = e.key === "ArrowRight" ? 1 : -1;
      const next = options[(idx + dir + n) % n];
      onChange(next.id);
    }
  };

  return (
    <div
      className={`seg glass-track${compact ? " compact" : ""}${className ? ` ${className}` : ""}`}
      role="tablist"
      aria-label={ariaLabel}
      style={{ "--n": n, "--i": idx } as CSSProperties}
      onKeyDown={onKey}
    >
      <div className="seg-thumb" />
      {options.map((o) => (
        <button
          key={o.id}
          type="button"
          role="tab"
          aria-selected={o.id === value}
          aria-label={o.ariaLabel}
          className={o.id === value ? "active" : ""}
          onClick={() => onChange(o.id)}
        >
          {o.label}
        </button>
      ))}
    </div>
  );
}

export function LiquidSwitch({
  on,
  onChange,
  label,
  disabled,
}: {
  on: boolean;
  onChange: (next: boolean) => void;
  label?: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      className={`liq-switch${on ? " on" : ""}`}
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!on)}
      onKeyDown={(e) => {
        if (e.key === " " || e.key === "Enter") {
          e.preventDefault();
          onChange(!on);
        }
      }}
    >
      <span className="liq-knob" />
    </button>
  );
}

export function usePrefers() {
  const [reducedMotion, setReducedMotion] = useState(false);
  const [reducedTransparency, setReducedTransparency] = useState(false);
  useLayoutEffect(() => {
    const m = window.matchMedia("(prefers-reduced-motion: reduce)");
    const t = window.matchMedia("(prefers-reduced-transparency: reduce)");
    const sync = () => {
      setReducedMotion(m.matches);
      setReducedTransparency(t.matches);
    };
    sync();
    m.addEventListener("change", sync);
    t.addEventListener("change", sync);
    return () => {
      m.removeEventListener("change", sync);
      t.removeEventListener("change", sync);
    };
  }, []);
  return { reducedMotion, reducedTransparency };
}
