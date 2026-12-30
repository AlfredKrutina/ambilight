import type { ScanMargins, SideMargin } from "../api";

export const BRI_SNAPS = [25, 50, 75, 100];

export function clamp(n: number, min: number, max: number) {
  return Math.min(max, Math.max(min, n));
}

export function magneticSnap(value: number, snaps: number[], magnet: number) {
  let best = value;
  let dist = magnet;
  for (const s of snaps) {
    const d = Math.abs(value - s);
    if (d <= dist) {
      dist = d;
      best = s;
    }
  }
  return best;
}

export function lightScrubDelta(
  dx: number,
  shift: boolean,
  alt: boolean,
  trackPx = 320,
  span = 100,
) {
  const width = Math.max(64, trackPx);
  const scale = alt ? 0.1 : shift ? 1.5 : 1;
  return (dx / width) * span * scale;
}

export function applyLightScrub(
  value: number,
  dx: number,
  opts: {
    shift?: boolean;
    alt?: boolean;
    min?: number;
    max?: number;
    trackPx?: number;
    snaps?: number[];
    magnet?: number;
  } = {},
) {
  const min = opts.min ?? 0;
  const max = opts.max ?? 100;
  const span = Math.max(0.001, max - min);
  const next = clamp(
    value + lightScrubDelta(dx, !!opts.shift, !!opts.alt, opts.trackPx ?? 320, span),
    min,
    max,
  );
  if (opts.alt) return next;
  return magneticSnap(next, opts.snaps ?? BRI_SNAPS, opts.magnet ?? 1.5);
}

export function wheelBrightness(value: number, dir: number, min = 0, max = 100, step = 1) {
  return clamp(value + (dir > 0 ? step : -step), min, max);
}

export function stepDial(
  value: number,
  delta: number,
  shift: boolean,
  min: number,
  max: number,
) {
  const step = shift ? 10 : 1;
  return clamp(Math.round(value + delta * step), min, max);
}

export type UndoEntry<T> = { label: string; state: T };

export class UndoStack<T> {
  private past: UndoEntry<T>[] = [];
  private future: UndoEntry<T>[] = [];
  private current: T;
  constructor(current: T) {
    this.current = current;
  }
  snapshot() {
    return this.current;
  }
  push(label: string, next: T) {
    this.past.push({ label, state: this.current });
    this.current = next;
    this.future = [];
  }
  undo(): T | null {
    const prev = this.past.pop();
    if (!prev) return null;
    this.future.push({ label: prev.label, state: this.current });
    this.current = prev.state;
    return this.current;
  }
  redo(): T | null {
    const nxt = this.future.pop();
    if (!nxt) return null;
    this.past.push({ label: nxt.label, state: this.current });
    this.current = nxt.state;
    return this.current;
  }
}

export function clampSide(side: SideMargin): SideMargin {
  let offset_pct = clamp(side.offset_pct, 0, 45);
  let depth_pct = clamp(side.depth_pct, 1, 40);
  if (offset_pct + depth_pct > 50) {
    depth_pct = clamp(50 - offset_pct, 1, 40);
    if (offset_pct + depth_pct > 50) {
      offset_pct = clamp(50 - depth_pct, 0, 45);
    }
  }
  return { offset_pct, depth_pct };
}

function shrinkPair(a: SideMargin, b: SideMargin): [SideMargin, SideMargin] {
  let left = { ...a };
  let right = { ...b };
  let sum = left.offset_pct + left.depth_pct + right.offset_pct + right.depth_pct;
  if (sum <= 100) return [left, right];
  const overflow = sum - 100;
  const da = left.depth_pct - 1;
  const db = right.depth_pct - 1;
  const depthRoom = Math.max(0, da + db);
  if (depthRoom >= overflow) {
    if (depthRoom > 0) {
      left.depth_pct = Math.max(1, left.depth_pct - overflow * (da / depthRoom));
      right.depth_pct = Math.max(1, right.depth_pct - overflow * (db / depthRoom));
    }
  } else {
    left.depth_pct = 1;
    right.depth_pct = 1;
    sum = left.offset_pct + left.depth_pct + right.offset_pct + right.depth_pct;
    if (sum > 100) {
      const extra = sum - 100;
      const oa = left.offset_pct;
      const ob = right.offset_pct;
      const offRoom = Math.max(0.001, oa + ob);
      left.offset_pct = Math.max(0, left.offset_pct - extra * (oa / offRoom));
      right.offset_pct = Math.max(0, right.offset_pct - extra * (ob / offRoom));
    }
  }
  return [clampSide(left), clampSide(right)];
}

export function clampMargins(m: ScanMargins): ScanMargins {
  const next: ScanMargins = {
    top: clampSide(m.top),
    right: clampSide(m.right),
    bottom: clampSide(m.bottom),
    left: clampSide(m.left),
  };
  const [top, bottom] = shrinkPair(next.top, next.bottom);
  const [left, right] = shrinkPair(next.left, next.right);
  return { top, right, bottom, left };
}

export function hsvToRgb(h: number, s: number, v = 1): [number, number, number] {
  const hue = ((h % 360) + 360) % 360;
  const sat = clamp(s, 0, 1);
  const val = clamp(v, 0, 1);
  const c = val * sat;
  const x = c * (1 - Math.abs(((hue / 60) % 2) - 1));
  const m = val - c;
  let r = 0;
  let g = 0;
  let b = 0;
  if (hue < 60) [r, g, b] = [c, x, 0];
  else if (hue < 120) [r, g, b] = [x, c, 0];
  else if (hue < 180) [r, g, b] = [0, c, x];
  else if (hue < 240) [r, g, b] = [0, x, c];
  else if (hue < 300) [r, g, b] = [x, 0, c];
  else [r, g, b] = [c, 0, x];
  return [Math.round((r + m) * 255), Math.round((g + m) * 255), Math.round((b + m) * 255)];
}

export function rgbToHsv(r: number, g: number, b: number): { h: number; s: number; v: number } {
  const rr = clamp(r, 0, 255) / 255;
  const gg = clamp(g, 0, 255) / 255;
  const bb = clamp(b, 0, 255) / 255;
  const max = Math.max(rr, gg, bb);
  const min = Math.min(rr, gg, bb);
  const d = max - min;
  let h = 0;
  if (d > 0) {
    if (max === rr) h = ((gg - bb) / d) % 6;
    else if (max === gg) h = (bb - rr) / d + 2;
    else h = (rr - gg) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: max === 0 ? 0 : d / max, v: max };
}

export function warmthFromXY(x: number, y: number): { hue: number; sat: number; kelvin: number } {
  const hue = clamp(x, 0, 1) * 360;
  const sat = clamp(y, 0, 1);
  const kelvin = Math.round(2700 + clamp(x, 0, 1) * 3800);
  return { hue, sat, kelvin };
}

export function macroEnergy(energy: number) {
  const e = clamp(energy, 0, 1);
  return {
    sensitivity: 0.25 + e * 0.7,
    speed: 0.2 + e * 0.75,
    saturation: 0.35 + e * 0.5,
    whiteLimit: 0.55 + (1 - e) * 0.35,
  };
}
