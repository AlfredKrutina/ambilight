import { Zap } from "lucide-react";
import { LightScrubber } from "./LightScrubber";
import { clamp } from "./headless";

export function MacroEnergy({
  value,
  pulse,
  label,
  onChange,
}: {
  value: number;
  pulse: number;
  label: string;
  onChange: (v: number) => void;
}) {
  const v = clamp(value, 0, 100);
  return (
    <div
      className="macro-energy"
      style={{ boxShadow: `0 0 ${6 + pulse * 12}px rgba(255,176,92,${0.12 + pulse * 0.28})` }}
    >
      <div className="macro-energy-head">
        <Zap size={14} />
        <span>{label}</span>
        <strong>{Math.round(v)}%</strong>
      </div>
      <LightScrubber compact hideValue value={v} onChange={onChange} ariaLabel={label} />
    </div>
  );
}
